//! The system's audio on Windows: a WASAPI loopback stream on the default
//! output, which is what cpal opens when it is asked for an input stream on
//! an output device. Mixed down to mono at the device's own rate, like the
//! macOS tap.
//!
//! Loopback has a catch the macOS tap does not: while nothing is playing,
//! Windows delivers no buffers at all. Left alone, the system track would
//! come out shorter than the microphone's and every remote voice would land
//! at the wrong minute of the transcript. So the stream keeps a clock: what
//! the wall clock says should have been written and was not is written as
//! silence, both when a buffer arrives late and, from a thread of its own,
//! while none arrive.

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub const SYSTEM_AUDIO_CHANNELS: u16 = 1;

/// When the stream last delivered a sample that wasn't digital silence.
pub type LastAudio = Arc<Mutex<Instant>>;

pub fn new_last_audio() -> LastAudio {
    Arc::new(Mutex::new(Instant::now()))
}

/// How far behind the wall clock the track may fall before silence is
/// written to catch up: a buffer is about 10 ms, a hiccup a few of them.
const SLACK: Duration = Duration::from_millis(200);
/// How often the filler looks while nothing arrives.
const FILL_EVERY: Duration = Duration::from_millis(250);

/// Frames written so far, against when the stream started.
struct Clock {
    started: Instant,
    written: u64,
    rate: u32,
    tx: Sender<Vec<f32>>,
}

impl Clock {
    fn due(&self) -> u64 {
        (self.started.elapsed().as_secs_f64() * f64::from(self.rate)) as u64
    }

    /// Writes silence up to `behind` frames short of where the clock is.
    fn catch_up(&mut self, behind: u64) {
        let target = self.due().saturating_sub(behind);
        let slack = (SLACK.as_secs_f64() * f64::from(self.rate)) as u64;
        if target > self.written + slack {
            let gap = (target - self.written) as usize;
            let _ = self.tx.send(vec![0.0; gap]);
            self.written += gap as u64;
        }
    }

    fn push(&mut self, mono: Vec<f32>) {
        // The buffer itself covers the last stretch of the clock.
        self.catch_up(mono.len() as u64);
        self.written += mono.len() as u64;
        let _ = self.tx.send(mono);
    }
}

pub struct SystemAudioCapture {
    _stream: Stream,
    stop: Arc<AtomicBool>,
    pub sample_rate: u32,
}

// Same as the microphone: the stream stays with the thread that made it.
unsafe impl Send for SystemAudioCapture {}

fn mono(data: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return data.to_vec();
    }
    data.chunks(channels).map(|frame| frame.iter().sum::<f32>() / frame.len() as f32).collect()
}

impl SystemAudioCapture {
    pub fn start(audio_tx: Sender<Vec<f32>>, last_audio: LastAudio) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .context("no hay una salida de audio por defecto que capturar")?;
        let supported = device
            .default_output_config()
            .context("la salida de audio no informa su formato")?;
        let sample_rate = supported.sample_rate().0;
        let channels = supported.channels() as usize;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        println!(
            "[stt-md] system audio: loopback on «{}» at {sample_rate} Hz, {channels} ch, {format:?}",
            device.name().unwrap_or_else(|_| "?".to_string())
        );

        let clock = Arc::new(Mutex::new(Clock { started: Instant::now(), written: 0, rate: sample_rate, tx: audio_tx }));
        let deliver = {
            let clock = clock.clone();
            move |samples: Vec<f32>| {
                if samples.iter().any(|s| *s != 0.0) {
                    *last_audio.lock() = Instant::now();
                }
                clock.lock().push(mono(&samples, channels));
            }
        };
        let err_fn = |err| eprintln!("[stt-md] system audio stream error: {err}");
        let stream = match format {
            SampleFormat::F32 => device.build_input_stream(
                &config,
                move |data: &[f32], _| deliver(data.to_vec()),
                err_fn,
                None,
            )?,
            SampleFormat::I16 => device.build_input_stream(
                &config,
                move |data: &[i16], _| deliver(data.iter().map(|s| f32::from(*s) / f32::from(i16::MAX)).collect()),
                err_fn,
                None,
            )?,
            SampleFormat::I32 => device.build_input_stream(
                &config,
                move |data: &[i32], _| deliver(data.iter().map(|s| *s as f32 / i32::MAX as f32).collect()),
                err_fn,
                None,
            )?,
            other => anyhow::bail!("formato de audio de salida no soportado: {other:?}"),
        };
        stream.play().context("no se pudo iniciar la captura del audio del sistema")?;

        let stop = Arc::new(AtomicBool::new(false));
        {
            let (clock, stop) = (clock.clone(), stop.clone());
            thread::Builder::new().name("system-audio-fill".into()).spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    thread::sleep(FILL_EVERY);
                    // A little behind the clock, so a buffer about to arrive
                    // is not doubled by silence written just before it.
                    let behind = (0.05 * f64::from(sample_rate)) as u64;
                    clock.lock().catch_up(behind);
                }
            })?;
        }

        Ok(Self { _stream: stream, stop, sample_rate })
    }
}

impl Drop for SystemAudioCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;

    #[test]
    fn frames_are_averaged_into_one_channel() {
        assert_eq!(mono(&[0.2, 0.4, -1.0, 1.0], 2), vec![0.3, 0.0]);
        assert_eq!(mono(&[0.5, 0.25], 1), vec![0.5, 0.25]);
    }

    #[test]
    fn a_stream_that_says_nothing_is_padded_with_silence() {
        let (tx, rx) = unbounded();
        let mut clock = Clock { started: Instant::now() - Duration::from_secs(2), written: 0, rate: 1_000, tx };
        clock.push(vec![0.5; 100]);
        let written: usize = rx.try_iter().map(|chunk| chunk.len()).sum();
        // Two seconds at 1 kHz: the late buffer arrives after some 1 900
        // frames of silence (the clock has moved on a little since).
        assert!((2_000..2_050).contains(&written), "{written}");
        assert_eq!(clock.written as usize, written);
        // Within the slack, nothing is added.
        clock.catch_up(0);
        assert_eq!(rx.try_iter().count(), 0);
    }
}
