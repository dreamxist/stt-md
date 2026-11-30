//! One dictation being recorded: the microphone, and whisper already at
//! work on what has been said so far.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use crossbeam_channel::{unbounded, Receiver};

use super::chunker::{Chunker, RATE};
use super::engine::EngineCache;
use super::meter::{self, AutoGain, Meter};
use crate::audio_utils::Resampler;
use crate::recording::mic::MicCapture;

/// What the worker needs to turn audio into text.
pub struct Whisper {
    pub engines: Arc<EngineCache>,
    pub model: PathBuf,
    pub language: String,
    pub prompt: Option<String>,
}

/// A finished dictation, before any cleanup.
pub struct Captured {
    /// What whisper heard. Partial, or empty, when `error` is set.
    pub text: String,
    /// Why the transcription failed, if it did. The audio is still here.
    pub error: Option<String>,
    /// Everything that was recorded, 16 kHz mono, for the history.
    pub samples: Vec<f32>,
    /// Loading the model, when this dictation had to.
    pub load: Duration,
    /// Pieces decoded while the dictation was still going.
    pub early_pieces: usize,
    /// Seconds of audio in the last piece, and how long it took to decode.
    pub tail_secs: f32,
    pub tail_decode: Duration,
}

pub struct Session {
    pub started: Instant,
    // Dropping the capture closes the channel, which is what ends the worker.
    mic: MicCapture,
    meter: Arc<Meter>,
    /// For the bars only, with when it was last asked.
    gain: parking_lot::Mutex<(AutoGain, Instant)>,
    cancelled: Arc<AtomicBool>,
    worker: JoinHandle<Option<Captured>>,
}

impl Session {
    /// Opens the microphone and starts decoding. A meeting being recorded
    /// has its own stream on the same device; CoreAudio serves both.
    pub fn start(whisper: Whisper) -> Result<Self> {
        let (tx, rx) = unbounded::<Vec<f32>>();
        let mic = MicCapture::start(tx)?;
        let heard = Arc::new(Meter::default());
        let cancelled = Arc::new(AtomicBool::new(false));
        let (rate, channels) = (mic.sample_rate, mic.channels);

        // Two threads so the meter keeps moving while a piece is decoded:
        // one brings the audio to 16 kHz as it arrives, the other decodes.
        let (pcm_tx, pcm_rx) = unbounded::<Vec<f32>>();
        let pump_meter = heard.clone();
        thread::spawn(move || {
            let mut resampler = Resampler::new(rate);
            let channels = usize::from(channels.max(1));
            while let Ok(chunk) = rx.recv() {
                let mono = meter::mono(chunk, channels);
                pump_meter.hear(&mono);
                let mut out = Vec::with_capacity(mono.len() * RATE / rate.max(1) as usize + 16);
                resampler.push(&mono, &mut out);
                if pcm_tx.send(out).is_err() {
                    return;
                }
            }
            let mut tail = Vec::new();
            resampler.finish(&mut tail);
            let _ = pcm_tx.send(tail);
        });

        let worker_cancelled = cancelled.clone();
        let worker = thread::spawn(move || decode(whisper, pcm_rx, &worker_cancelled));
        let gain = parking_lot::Mutex::new((AutoGain::default(), Instant::now()));
        Ok(Self { started: Instant::now(), mic, meter: heard, gain, cancelled, worker })
    }

    /// Microphone level since it was last asked, 0 to 1, as the bars of
    /// the floating recorder draw it.
    pub fn level(&self) -> f32 {
        let mut gain = self.gain.lock();
        let dt = gain.1.elapsed().as_secs_f32();
        gain.1 = Instant::now();
        gain.0.show(self.meter.recent(), dt)
    }

    /// Closes the microphone; what is left is waiting for whisper, which
    /// [`Pending::wait`] does from any thread. Call this one from the thread
    /// that started the session: the audio stream is not to be dropped from
    /// another.
    pub fn release(self) -> Pending {
        let spoken = self.started.elapsed();
        drop(self.mic);
        Pending { spoken, peak_level: self.meter.peak(), worker: self.worker }
    }

    /// Closes the microphone and throws the dictation away.
    pub fn cancel(self) {
        self.cancelled.store(true, Ordering::Relaxed);
        drop(self.mic);
    }
}

/// A dictation whose microphone is closed and whose last piece is being
/// decoded.
pub struct Pending {
    /// How long the microphone was open.
    pub spoken: Duration,
    /// The loudest the microphone got, as an RMS: near zero means it heard
    /// nothing, whatever was said.
    pub peak_level: f32,
    worker: JoinHandle<Option<Captured>>,
}

impl Pending {
    pub fn wait(self) -> Result<Captured> {
        self.worker
            .join()
            .map_err(|_| anyhow!("the dictation worker panicked"))?
            .ok_or_else(|| anyhow!("the dictation was cancelled"))
    }
}

/// `None` when the dictation was cancelled.
fn decode(whisper: Whisper, pcm: Receiver<Vec<f32>>, cancelled: &AtomicBool) -> Option<Captured> {
    // Loaded here, off the main thread, while the person is already talking.
    let loaded = whisper.engines.get(&whisper.model);
    let mut chunker = Chunker::default();
    let mut samples = Vec::new();
    let mut texts: Vec<String> = Vec::new();
    let mut error: Option<String> = None;
    let mut early_pieces = 0;
    let transcribe = |piece: &[f32]| -> Result<String> {
        let (engine, _) = loaded.as_ref().map_err(|e| anyhow!("{e:#}"))?;
        engine.transcribe_dictation(piece, &whisper.language, whisper.prompt.as_deref())
    };

    while let Ok(chunk) = pcm.recv() {
        samples.extend_from_slice(&chunk);
        chunker.push(&chunk);
        // After a failure the audio is still collected: it is what is left
        // of the dictation, and it goes to the history folder.
        while error.is_none() && !cancelled.load(Ordering::Relaxed) {
            let Some(piece) = chunker.take_ready() else { break };
            match transcribe(&piece) {
                Ok(text) => {
                    texts.push(text);
                    early_pieces += 1;
                }
                Err(e) => error = Some(format!("{e:#}")),
            }
        }
    }
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let tail = chunker.take_rest();
    let tail_secs = tail.len() as f32 / RATE as f32;
    let started = Instant::now();
    if error.is_none() {
        match transcribe(&tail) {
            Ok(text) => texts.push(text),
            Err(e) => error = Some(format!("{e:#}")),
        }
    }
    let tail_decode = started.elapsed();
    whisper.engines.touch();

    Some(Captured {
        text: texts.iter().map(|t| t.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" "),
        samples,
        error,
        load: loaded.map(|(_, took)| took).unwrap_or_default(),
        early_pieces,
        tail_secs,
        tail_decode,
    })
}
