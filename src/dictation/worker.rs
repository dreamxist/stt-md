//! The one thread that turns a finished capture into text: whisper, the
//! cleanup pass, replacements, history, paste. It owns the whisper model so
//! it stays loaded between dictations and is dropped after a quiet spell.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};

use super::clipboard::{InsertOptions, PasteOutcome, insert};
use super::history::{DictationEntry, HistoryStore, audio_path, private_file};
use super::macos::{SystemKeys, SystemPasteboard};
use super::prompt::{AppContext, build_cleanup_prompt, parse_cleanup};
use super::settings::{Mode, ModeKind};
use super::text::{apply_replacements, vocabulary_prompt};
use crate::audio_utils::resample_to_16k;
use crate::config::Config;
use crate::llm::provider::first_ok;
use crate::transcription::whisper::{DEFAULT_INITIAL_PROMPT, WhisperEngine};

/// Shorter than this is a slip of the finger, not a dictation.
const MIN_AUDIO: Duration = Duration::from_millis(400);
/// How long the app in front gets to read the pasteboard after ⌘V.
const PASTE_SETTLE: Duration = Duration::from_millis(300);
/// Voiced audio a dictation needs before whisper is run: a short reply.
const MIN_VOICED_MS: u64 = 200;
const CLOUD_TIMEOUT: Duration = Duration::from_secs(8);
const LOCAL_TIMEOUT: Duration = Duration::from_secs(20);

pub struct Run {
    pub id: String,
    pub at: DateTime<Local>,
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub context: AppContext,
    /// The app the dictation started in; the text is only pasted there.
    pub target_pid: Option<i32>,
    pub mode: Mode,
    pub cfg: Arc<Config>,
    pub released: Instant,
}

pub enum Job {
    /// The key went down: load the model while he speaks.
    Warm(Arc<Config>),
    Run(Box<Run>),
    /// Paste a past dictation again, from the window.
    Paste { text: String, after: Duration, cfg: Arc<Config> },
}

pub enum Event {
    Polishing,
    Done { entry: Box<DictationEntry>, outcome: PasteOutcome },
    /// Nothing was said, or it was too short.
    Empty,
    Failed(String),
    Pasted(PasteOutcome),
}

pub fn spawn(history: Arc<HistoryStore>, audio_dir: PathBuf, on_event: impl Fn(Event) + Send + 'static) -> Sender<Job> {
    let (tx, rx) = unbounded();
    std::thread::Builder::new()
        .name("dictation-worker".into())
        .spawn(move || Worker { history, audio_dir, engine: None, on_event: Box::new(on_event) }.run(rx))
        .expect("spawn dictation worker");
    tx
}

struct Loaded {
    path: PathBuf,
    engine: WhisperEngine,
    last_used: Instant,
    unload_after: Duration,
}

struct Worker {
    history: Arc<HistoryStore>,
    audio_dir: PathBuf,
    engine: Option<Loaded>,
    on_event: Box<dyn Fn(Event) + Send>,
}

pub fn model_path(cfg: &Config) -> PathBuf {
    let own = crate::paths::models_dir().join(&cfg.dictation.whisper_model_filename);
    if own.exists() { own } else { cfg.whisper_model_path() }
}

impl Worker {
    fn run(mut self, rx: Receiver<Job>) {
        loop {
            match rx.recv_timeout(Duration::from_secs(30)) {
                Ok(Job::Warm(cfg)) => {
                    if let Err(e) = self.engine(&cfg) {
                        eprintln!("[stt-md] dictation: could not load whisper: {e:#}");
                    }
                }
                Ok(Job::Run(run)) => self.dictate(*run),
                Ok(Job::Paste { text, after, cfg }) => {
                    std::thread::sleep(after);
                    let outcome = paste(&text, &cfg, None);
                    (self.on_event)(Event::Pasted(outcome));
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            let idle = self.engine.as_ref().is_some_and(|l| l.last_used.elapsed() >= l.unload_after);
            if idle {
                self.engine = None;
                println!("[stt-md] dictation: whisper model unloaded after being idle");
            }
        }
    }

    fn engine(&mut self, cfg: &Config) -> anyhow::Result<&WhisperEngine> {
        let path = model_path(cfg);
        let unload_after = Duration::from_secs(cfg.dictation.unload_after_min.max(1) * 60);
        let stale = self.engine.as_ref().is_none_or(|l| l.path != path);
        if stale {
            self.engine = None;
            let t = Instant::now();
            let engine = WhisperEngine::load(&path)?.with_min_voiced_ms(MIN_VOICED_MS);
            println!(
                "[stt-md] dictation: loaded {} in {} ms",
                path.file_name().unwrap_or_default().to_string_lossy(),
                t.elapsed().as_millis()
            );
            self.engine = Some(Loaded { path, engine, last_used: Instant::now(), unload_after });
        }
        let loaded = self.engine.as_mut().expect("just loaded");
        loaded.last_used = Instant::now();
        loaded.unload_after = unload_after;
        Ok(&loaded.engine)
    }

    fn dictate(&mut self, run: Run) {
        let cfg = run.cfg.clone();
        let d = &cfg.dictation;
        let samples = resample_to_16k(&run.samples, run.sample_rate);
        let duration_ms = (samples.len() as u64 * 1000) / 16_000;
        if Duration::from_millis(duration_ms) < MIN_AUDIO {
            (self.on_event)(Event::Empty);
            return;
        }

        let base = cfg.whisper_initial_prompt.as_deref().unwrap_or(DEFAULT_INITIAL_PROMPT);
        let prompt = vocabulary_prompt(base, &d.vocabulary);
        let language = cfg.whisper_language.clone();
        let segments = match self.engine(&cfg).and_then(|e| e.transcribe(&samples, &language, Some(&prompt))) {
            Ok(s) => s,
            Err(e) => {
                (self.on_event)(Event::Failed(format!("{e:#}")));
                return;
            }
        };
        let joined = segments.iter().map(|s| s.text.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
        let raw = apply_replacements(joined.trim(), &d.replacements);
        let raw_ms = run.released.elapsed().as_millis();
        if raw.is_empty() {
            println!("[stt-md] dictation {}: {:.1}s of audio, nothing heard (raw in {raw_ms} ms)", run.id, duration_ms as f64 / 1000.0);
            (self.on_event)(Event::Empty);
            return;
        }

        let (text, model) = match run.mode.kind {
            ModeKind::Raw => (raw.clone(), None),
            ModeKind::Clean => {
                (self.on_event)(Event::Polishing);
                match clean(&raw, &run, &cfg) {
                    Some((text, model)) => (apply_replacements(&text, &d.replacements), Some(model)),
                    None => (raw.clone(), None),
                }
            }
        };
        let clean_ms = run.released.elapsed().as_millis();

        let audio = (d.keep_audio_days > 0)
            .then(|| audio_path(&self.audio_dir, &run.id))
            .filter(|p| write_wav(p, &samples).map_err(|e| eprintln!("[stt-md] dictation audio not kept: {e:#}")).is_ok());
        let entry = DictationEntry {
            id: run.id.clone(),
            at: run.at,
            mode: run.mode.name.clone(),
            text: text.clone(),
            raw,
            app: run.context.app_name.clone(),
            window: run.context.window_title.clone(),
            duration_ms,
            model: model.clone(),
            audio,
        };
        // Saved before pasting: whatever happens to the paste, the text is
        // in the window's history.
        if let Err(e) = self.history.append(&entry) {
            eprintln!("[stt-md] dictation history not written: {e:#}");
        }
        // The app stays open for weeks; startup alone would never expire audio.
        if let Err(e) = self.history.sweep_audio(d.keep_audio_days, Local::now()) {
            eprintln!("[stt-md] dictation audio sweep failed: {e:#}");
        }
        let outcome = paste(&text, &cfg, run.target_pid);
        println!(
            "[stt-md] dictation {}: {:.1}s of audio, mode {}, raw in {raw_ms} ms, final in {clean_ms} ms ({}), pasted in {} ms, {:?}",
            run.id,
            duration_ms as f64 / 1000.0,
            run.mode.name,
            model.as_deref().unwrap_or("sin limpieza"),
            run.released.elapsed().as_millis(),
            outcome,
        );
        (self.on_event)(Event::Done { entry: Box::new(entry), outcome });
    }
}

/// The cleanup models in order; the first answer that parses wins.
fn clean(raw: &str, run: &Run, cfg: &Config) -> Option<(String, String)> {
    let d = &cfg.dictation;
    let ctx = &run.context;
    let prompt = build_cleanup_prompt(raw, ctx, &d.vocabulary, run.mode.instructions.as_deref());
    let providers = cfg.llm_chain();
    let t = Instant::now();
    let found = first_ok(&providers, |p| {
        let wait = if p.is_local() { LOCAL_TIMEOUT } else { CLOUD_TIMEOUT };
        let answer = p.generate_json(&prompt, Some(wait))?;
        parse_cleanup(&answer, raw).ok_or_else(|| anyhow::anyhow!("unusable cleanup answer"))
    });
    match found {
        Ok((text, p)) => Some((text, p.label())),
        Err(e) => {
            eprintln!("[stt-md] dictation cleanup failed after {} ms, pasting the raw text: {e}", t.elapsed().as_millis());
            None
        }
    }
}

fn paste(text: &str, cfg: &Config, target_pid: Option<i32>) -> PasteOutcome {
    // He switched apps while it was being transcribed: ⌘V would land in the
    // wrong window, so the text waits on the pasteboard instead.
    let moved = target_pid.is_some_and(|pid| super::macos::frontmost(false).1 != Some(pid));
    if moved {
        println!("[stt-md] dictation: the app in front changed, left on the pasteboard");
    }
    let opts = InsertOptions {
        paste: cfg.dictation.paste && !moved,
        restore: cfg.dictation.restore_clipboard,
        settle: PASTE_SETTLE,
    };
    insert(text, &mut SystemPasteboard, &mut SystemKeys, &opts, &mut std::thread::sleep)
}

fn write_wav(path: &std::path::Path, samples: &[f32]) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let file = private_file().write(true).truncate(true).open(path)?;
    let mut w = hound::WavWriter::new(std::io::BufWriter::new(file), spec)?;
    for s in samples {
        w.write_sample((s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16)?;
    }
    w.finalize()?;
    Ok(())
}
