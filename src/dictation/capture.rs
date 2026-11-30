//! Microphone capture for one dictation, kept in memory: dictations are
//! short, and transcribing straight from memory saves writing and reading a
//! file in the seconds that matter.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread::JoinHandle;
use std::time::Instant;

use anyhow::Result;
use crossbeam_channel::unbounded;

use crate::recording::mic::MicCapture;

pub struct Capture {
    mic: MicCapture,
    collector: JoinHandle<Vec<f32>>,
    level: Arc<AtomicU32>,
    pub started: Instant,
    pub sample_rate: u32,
}

impl Capture {
    /// Opens its own input stream. CoreAudio lets several streams share the
    /// mic, so a meeting being recorded keeps its own untouched.
    pub fn start() -> Result<Self> {
        let (tx, rx) = unbounded::<Vec<f32>>();
        let mic = MicCapture::start(tx)?;
        let channels = usize::from(mic.channels.max(1));
        let sample_rate = mic.sample_rate;
        let level = Arc::new(AtomicU32::new(0));
        let meter = level.clone();
        let collector = std::thread::Builder::new()
            .name("dictation-mic".into())
            .spawn(move || {
                let mut mono = Vec::with_capacity(sample_rate as usize * 60);
                for chunk in rx {
                    let start = mono.len();
                    mono.extend(chunk.chunks(channels).map(|f| f.iter().sum::<f32>() / f.len() as f32));
                    let fresh = &mono[start..];
                    if !fresh.is_empty() {
                        let rms = (fresh.iter().map(|s| s * s).sum::<f32>() / fresh.len() as f32).sqrt();
                        meter.store(rms.to_bits(), Ordering::Relaxed);
                    }
                }
                mono
            })?;
        Ok(Self { mic, collector, level, started: Instant::now(), sample_rate })
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Stop the stream and hand back mono samples at the device rate.
    pub fn finish(self) -> Vec<f32> {
        // Dropping the stream drops its callback and with it the sender, which
        // ends the collector's loop.
        drop(self.mic);
        self.collector.join().unwrap_or_default()
    }
}
