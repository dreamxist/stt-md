//! The whisper model for dictation, kept in memory between dictations.
//!
//! Loading the model takes longer than decoding a short dictation, so it is
//! loaded once — while the first dictation is still being spoken — and let
//! go only after the app has gone a while without one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use parking_lot::Mutex;

use crate::transcription::whisper::WhisperEngine;

struct Loaded {
    path: PathBuf,
    engine: Arc<WhisperEngine>,
    last_used: Instant,
}

#[derive(Default)]
pub struct EngineCache {
    loaded: Mutex<Option<Loaded>>,
}

impl EngineCache {
    /// The engine for `model`, loading it if another one, or none, is in
    /// memory. Returns how long the load took, zero when it was there.
    ///
    /// The lock is held through the load on purpose: two dictations started
    /// back to back wait for one load instead of each doing their own.
    pub fn get(&self, model: &Path) -> Result<(Arc<WhisperEngine>, Duration)> {
        let mut loaded = self.loaded.lock();
        if let Some(l) = loaded.as_mut().filter(|l| l.path == model) {
            l.last_used = Instant::now();
            return Ok((l.engine.clone(), Duration::ZERO));
        }
        // The old model goes first: two of them at once is twice the memory.
        *loaded = None;
        let started = Instant::now();
        let engine = Arc::new(WhisperEngine::load(model)?);
        let took = started.elapsed();
        *loaded = Some(Loaded { path: model.to_path_buf(), engine: engine.clone(), last_used: Instant::now() });
        Ok((engine, took))
    }

    /// Marks the model as just used, so the idle clock starts at the end of
    /// a dictation and not at its beginning.
    pub fn touch(&self) {
        if let Some(l) = self.loaded.lock().as_mut() {
            l.last_used = Instant::now();
        }
    }

    /// Lets the model go once it has not been used for `idle`. Returns
    /// whether it was unloaded now.
    pub fn unload_if_idle(&self, idle: Duration) -> bool {
        // Asked from the main loop, which must not wait: a lock that is
        // held means a model is being loaded or looked up, so it is in use.
        let Some(mut loaded) = self.loaded.try_lock() else {
            return false;
        };
        let stale = loaded.as_ref().is_some_and(|l| l.last_used.elapsed() >= idle);
        if stale {
            *loaded = None;
        }
        stale
    }

    pub fn is_loaded(&self) -> bool {
        self.loaded.lock().is_some()
    }
}
