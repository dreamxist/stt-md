//! A dictation from the key going down to the text being pasted.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use chrono::{DateTime, Local};

use super::clipboard::{self, Inserted, Keystrokes};
use super::engine::EngineCache;
use super::history::{self, Entry, Store};
use super::os::{self as macos, FrontApp, SystemKeys, SystemPasteboard};
use super::prompt::{self, AppContext};
use super::session::{Captured, Pending, Session, Whisper};
use super::settings::ModeConfig;
use super::{polish, replacements};
use crate::config::Config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Listening,
    Transcribing,
    Polishing,
}

impl Stage {
    /// As the floating recorder words it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Listening => "escuchando",
            Self::Transcribing => "transcribiendo",
            Self::Polishing => "puliendo",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Pasted,
    /// No Accessibility permission: the text waits on the pasteboard.
    OnPasteboard,
    /// Nothing was said.
    Silent,
    /// Whisper failed; the audio is in the history folder.
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum Event {
    Stage(Stage),
    /// What whisper heard, when a language model is about to clean it.
    Raw(String),
    /// The dictation is over, one way or another.
    Done(Outcome),
}

/// What a dictation carries from its start to its end, besides the audio.
struct Job {
    cfg: Arc<Config>,
    mode_name: String,
    mode: ModeConfig,
    front: Option<FrontApp>,
    at: DateTime<Local>,
}

struct Active {
    session: Session,
    job: Job,
}

pub struct Controller {
    engines: Arc<EngineCache>,
    store: Store,
    active: Option<Active>,
    /// Dictations between the key coming up and the text being pasted.
    processing: Arc<AtomicUsize>,
    emit: Arc<dyn Fn(Event) + Send + Sync>,
}

impl Controller {
    /// `emit` is called from worker threads.
    pub fn new(store: Store, emit: impl Fn(Event) + Send + Sync + 'static) -> Self {
        Self {
            engines: Arc::new(EngineCache::default()),
            store,
            active: None,
            processing: Arc::new(AtomicUsize::new(0)),
            emit: Arc::new(emit),
        }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn is_listening(&self) -> bool {
        self.active.is_some()
    }

    pub fn is_busy(&self) -> bool {
        self.active.is_some() || self.processing.load(Ordering::Relaxed) > 0
    }

    /// Microphone level since it was last asked, 0 to 1.
    pub fn level(&self) -> f32 {
        self.active.as_ref().map_or(0.0, |a| a.session.level())
    }

    /// Loads the whisper model on another thread, so a dictation started
    /// later finds it in memory.
    pub fn preload(&self, model: std::path::PathBuf) {
        let engines = self.engines.clone();
        thread::spawn(move || match engines.get(&model) {
            Ok((_, took)) => println!("[stt-md] dictation model preloaded in {}", secs(took)),
            Err(e) => eprintln!("[stt-md] dictation model not preloaded: {e:#}"),
        });
    }

    pub fn elapsed(&self) -> Duration {
        self.active.as_ref().map_or(Duration::ZERO, |a| a.session.started.elapsed())
    }

    /// Starts listening. `picked_mode` is the mode chosen in the window and
    /// `front` the app that has the keyboard, which is where the text goes.
    pub fn start(&mut self, cfg: Arc<Config>, picked_mode: Option<&str>, front: Option<FrontApp>) -> Result<()> {
        if self.active.is_some() {
            return Ok(());
        }
        let (mode_name, mode) = cfg.dictation.active_mode(picked_mode);
        let session = Session::start(Whisper {
            engines: self.engines.clone(),
            model: cfg.dictation_whisper_model_path(),
            language: cfg.whisper_language.clone(),
            prompt: prompt::whisper_prompt(&cfg.dictation.vocabulary),
        })?;
        self.active = Some(Active { session, job: Job { cfg, mode_name, mode, front, at: Local::now() } });
        (self.emit)(Event::Stage(Stage::Listening));
        Ok(())
    }

    /// The key came up: the rest happens on its own thread and ends with
    /// `Event::Done`.
    pub fn stop(&mut self) {
        let Some(active) = self.active.take() else {
            return;
        };
        self.processing.fetch_add(1, Ordering::Relaxed);
        // Every wait is counted from here: the moment the key came up.
        let released = Instant::now();
        let (pending, job) = (active.session.release(), active.job);
        let (store, engines, processing, emit) =
            (self.store.clone(), self.engines.clone(), self.processing.clone(), self.emit.clone());
        thread::spawn(move || {
            let outcome = finish(pending, job, released, &store, &*emit);
            engines.touch();
            processing.fetch_sub(1, Ordering::Relaxed);
            emit(Event::Done(outcome));
        });
    }

    /// Throws away what is being recorded.
    pub fn cancel(&mut self) {
        if let Some(active) = self.active.take() {
            active.session.cancel();
            println!("[stt-md] dictation cancelled");
        }
    }

    /// Lets the whisper model go when dictation has been quiet for a while.
    pub fn unload_idle_model(&self, idle: Duration) {
        if !self.is_busy() && self.engines.unload_if_idle(idle) {
            println!("[stt-md] dictation model unloaded after {} min idle", idle.as_secs() / 60);
        }
    }
}

fn secs(d: Duration) -> String {
    format!("{:.2}s", d.as_secs_f32())
}

fn save_audio(path: &Path, samples: &[f32]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for sample in samples {
        writer.write_sample((sample * f32::from(i16::MAX)).clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}

/// Everything after the key comes up. Each step is timed from that moment,
/// which is what the person waiting counts from.
fn finish(
    pending: Pending,
    job: Job,
    released: Instant,
    store: &Store,
    emit: &(dyn Fn(Event) + Send + Sync),
) -> Outcome {
    let Job { cfg, mode_name, mode, front, at } = job;
    let spoken = pending.spoken;
    let peak_level = pending.peak_level;
    emit(Event::Stage(Stage::Transcribing));
    let captured = match pending.wait() {
        Ok(captured) => captured,
        Err(e) => return Outcome::Failed(format!("{e:#}")),
    };
    let raw_after = released.elapsed();
    let Captured { text: raw, samples, error, load, early_pieces, tail_secs, tail_decode } = captured;

    let id = history::new_id(at);
    let keep_audio = cfg.dictation.keep_audio_days > 0 || error.is_some();
    let audio = keep_audio
        .then(|| store.audio_path(&id))
        .filter(|path| match save_audio(path, &samples) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("[stt-md] dictation audio not saved: {e:#}");
                false
            }
        })
        .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()));
    let app = front.clone().unwrap_or_default();
    let entry = |text: &str, model: Option<String>, polish: Option<Duration>, pasted: bool| Entry {
        id: id.clone(),
        at,
        text: text.to_string(),
        raw: raw.clone(),
        mode: mode_name.clone(),
        app: app.name.clone(),
        bundle_id: Some(app.bundle_id.clone()).filter(|b| !b.is_empty()),
        duration_ms: spoken.as_millis() as u64,
        audio: audio.clone(),
        model,
        polish_ms: polish.map(|took| took.as_millis() as u64),
        pasted,
    };
    let record = |entry: &Entry| {
        if let Err(e) = store.append(entry) {
            eprintln!("[stt-md] dictation not written to the history: {e:#}");
        }
    };

    if let Some(error) = error {
        eprintln!("[stt-md] dictation: transcription failed after {}: {error}", secs(raw_after));
        // What was decoded before the failure, if anything, is kept.
        record(&entry(&raw, None, None, false));
        return Outcome::Failed(error);
    }
    if raw.trim().is_empty() {
        println!(
            "[stt-md] dictation: {} of audio, no speech; nothing pasted (peak_level={peak_level:.4})",
            secs(spoken)
        );
        if let Some(name) = &audio {
            let _ = std::fs::remove_file(store.audio_dir().join(name));
        }
        return Outcome::Silent;
    }

    let mut model = None;
    let mut polish_took = Duration::ZERO;
    let mut llm_note = String::from("none");
    let mut reasoned = false;
    let mut thinking = "none";
    let mut text = raw.clone();
    if mode.llm {
        emit(Event::Raw(raw.clone()));
        emit(Event::Stage(Stage::Polishing));
        let context = AppContext {
            app: app.name.clone(),
            bundle_id: app.bundle_id.clone(),
            window_title: front.as_ref().and_then(|f| macos::window_title(f.pid)),
            selected_text: cfg.dictation.selected_text_context.then(macos::selected_text).flatten(),
        };
        let request = prompt::polish_prompt(mode.prompt.as_deref(), &raw, &context, &cfg.dictation.vocabulary);
        let asked = Instant::now();
        let reply = polish::polish(&cfg, &request, &raw);
        polish_took = asked.elapsed();
        match reply {
            Ok(polished) => match {
                reasoned = polished.reasoned;
                thinking = polished.thinking;
                prompt::clean_reply(&polished.text, &raw)
            } {
                Some(clean) => {
                    llm_note = polished.model.clone();
                    text = clean;
                    model = Some(polished.model);
                }
                None => llm_note = format!("{},refused-raw-used", polished.model),
            },
            Err(e) => {
                llm_note = String::from("failed-raw-used");
                crate::notifications::dictation_raw(&e);
            }
        }
    }
    let text = replacements::apply(&text, &cfg.dictation.replacements);

    // On record before the paste is tried, so nothing after this can lose it.
    let keys = SystemKeys;
    let polished_in = model.is_some().then_some(polish_took);
    record(&entry(&text, model, polished_in, keys.allowed()));
    let pasting = Instant::now();
    let mut paste_took = None;
    let inserted = clipboard::insert(&SystemPasteboard, &keys, &text, || {
        // ⌘V is out; what follows is only the wait to put the pasteboard back.
        paste_took = Some(pasting.elapsed());
        thread::sleep(Duration::from_millis(cfg.dictation.restore_clipboard_ms));
    });
    let paste_took = paste_took.unwrap_or_else(|| pasting.elapsed());
    let total = pasting.duration_since(released) + paste_took;
    store.sweep_audio(cfg.dictation.keep_audio_days, SystemTime::now());

    // One line per dictation, `key=value`, to grep and to measure:
    // record is how long the microphone was open, transcribe is from the
    // key coming up to the raw text, polish is the language model, paste is
    // writing the pasteboard and sending ⌘V, and total is from the key
    // coming up to ⌘V.
    println!(
        "[stt-md] dictation timing: record={} transcribe={} polish={} paste={} total={} peak_level={:.4} tail_audio={:.1}s \
         tail_decode={} early_pieces={} model_load={} whisper={} llm={} thinking={} reasoned={} mode={} result={} app={}",
        secs(spoken),
        secs(raw_after),
        secs(polish_took),
        secs(paste_took),
        secs(total),
        peak_level,
        tail_secs,
        secs(tail_decode),
        early_pieces,
        secs(load),
        cfg.dictation_whisper_model_path().file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        llm_note,
        thinking,
        reasoned,
        mode_name,
        match inserted {
            Inserted::Pasted => "pasted",
            Inserted::OnPasteboard => "on-pasteboard-no-accessibility",
        },
        if app.name.is_empty() { "?" } else { &app.name },
    );
    match inserted {
        Inserted::Pasted => Outcome::Pasted,
        Inserted::OnPasteboard => Outcome::OnPasteboard,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repasted {
    Pasted,
    /// No Accessibility permission; the text is on the pasteboard.
    NoPermission,
    /// The app it was dictated into is not running; the text is on the
    /// pasteboard.
    AppGone,
}

/// Puts a text from the history back where the cursor is, in the app it was
/// dictated into. The click came from this app's own window, so pasting
/// right away would paste into that window: the other app is brought to
/// the front first, and when it is gone the text is only copied.
pub fn paste_again(entry: &Entry, restore_after: Duration) -> Repasted {
    if !entry.bundle_id.as_deref().is_some_and(macos::activate) {
        copy(&entry.text);
        return Repasted::AppGone;
    }
    // The app needs a moment to become the one that gets the keys.
    thread::sleep(Duration::from_millis(350));
    match clipboard::insert(&SystemPasteboard, &SystemKeys, &entry.text, || thread::sleep(restore_after)) {
        Inserted::Pasted => Repasted::Pasted,
        Inserted::OnPasteboard => Repasted::NoPermission,
    }
}

/// Leaves a text from the history on the pasteboard.
pub fn copy(text: &str) {
    use super::clipboard::Pasteboard;
    SystemPasteboard.write_text(text);
}
