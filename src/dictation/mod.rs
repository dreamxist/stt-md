//! System-wide dictation: a lone modifier key starts it, the mic is captured
//! on its own stream, whisper and an optional LLM pass turn it into text, and
//! the text is pasted into whatever app is in front. Separate from meetings:
//! no note, no queue; each dictation goes to its own history.

pub mod clipboard;
pub mod history;
pub mod import;
pub mod keys;
pub mod prompt;
pub mod settings;
pub mod text;

pub mod capture;
pub mod macos;
pub mod worker;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use chrono::Local;
use crossbeam_channel::{Receiver, Sender, unbounded};
use serde::Serialize;

use crate::config::Config;
use crate::notifications;
use capture::Capture;
use clipboard::PasteOutcome;
use history::{HistoryStore, new_id};
use keys::{Action, KeyEvent, Shortcut, TriggerKey};
use prompt::AppContext;
use worker::{Event, Job, Run};

/// Without Input Monitoring the tap cannot start; try again now and then,
/// since granting it does not always need a relaunch.
const TAP_RETRY: Duration = Duration::from_secs(10);
/// Most dictations the window lists; the file keeps them all.
const WINDOW_ITEMS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Listening,
    Transcribing,
    Polishing,
}

impl Phase {
    pub fn word(self) -> &'static str {
        match self {
            Self::Idle => "",
            Self::Listening => "escuchando",
            Self::Transcribing => "transcribiendo",
            Self::Polishing => "puliendo",
        }
    }
}

/// What the pill shows while a dictation is under way.
#[derive(Debug, Clone, Serialize)]
pub struct PageDictation {
    pub phase: &'static str,
    pub timer: String,
}

/// What the window's Dictado section shows besides the history.
#[derive(Debug, Clone, Serialize)]
pub struct PageDictationInfo {
    pub enabled: bool,
    pub listening: bool,
    pub key: String,
    pub mode: String,
    pub modes: Vec<String>,
    pub vocabulary: Vec<String>,
    pub replacements: usize,
}

#[derive(Serialize)]
struct WindowItem<'a> {
    id: &'a str,
    at: String,
    mode: &'a str,
    app: &'a str,
    text: &'a str,
    raw: &'a str,
    secs: u64,
    model: Option<&'a str>,
}

struct Active {
    capture: Capture,
    context: AppContext,
    pid: Option<i32>,
    confirmed: bool,
}

pub struct Dictation {
    shortcut: Shortcut,
    epoch: Instant,
    key_tx: Sender<(KeyEvent, Instant)>,
    key_rx: Receiver<(KeyEvent, Instant)>,
    wake: Arc<dyn Fn() + Send + Sync>,
    tap_running: bool,
    last_tap_try: Option<Instant>,
    asked_input_monitoring: bool,
    active: Option<Active>,
    phase: Phase,
    worker: Sender<Job>,
    events: Receiver<Event>,
    history: Arc<HistoryStore>,
    /// The history changed: the window's list needs a refresh.
    pub history_changed: bool,
}

impl Dictation {
    pub fn new(cfg: &Config, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let history = Arc::new(HistoryStore::new(crate::paths::dictation_history_file()));
        let (events_tx, events) = unbounded();
        let worker = {
            let wake = wake.clone();
            worker::spawn(history.clone(), crate::paths::dictation_audio_dir(), move |e| {
                let _ = events_tx.send(e);
                wake();
            })
        };
        if let Err(e) = history.sweep_audio(cfg.dictation.keep_audio_days, Local::now()) {
            eprintln!("[stt-md] dictation audio sweep failed: {e:#}");
        }
        let (key_tx, key_rx) = unbounded();
        let mut d = Self {
            shortcut: Shortcut::new(cfg.dictation.tap_max_ms),
            epoch: Instant::now(),
            key_tx,
            key_rx,
            wake,
            tap_running: false,
            last_tap_try: None,
            asked_input_monitoring: false,
            active: None,
            phase: Phase::Idle,
            worker,
            events,
            history,
            history_changed: true,
        };
        d.apply_config(cfg);
        d
    }

    /// After a config reload: new key, threshold or retention.
    pub fn apply_config(&mut self, cfg: &Config) {
        if self.shortcut.is_idle() {
            self.shortcut = Shortcut::new(cfg.dictation.tap_max_ms);
        }
        if cfg.dictation.trigger().is_none() {
            eprintln!(
                "[stt-md] dictation key {:?} is unknown; using {}",
                cfg.dictation.key,
                TriggerKey::RightCommand.word()
            );
        }
        macos::set_trigger(Self::trigger(cfg));
    }

    fn trigger(cfg: &Config) -> TriggerKey {
        cfg.dictation.trigger().unwrap_or(TriggerKey::RightCommand)
    }

    fn ms(&self, at: Instant) -> u64 {
        at.saturating_duration_since(self.epoch).as_millis() as u64
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Anything on screen or about to be: the pill stays up and the loop
    /// ticks fast enough for the hold threshold and the meter.
    pub fn is_active(&self) -> bool {
        self.phase != Phase::Idle || !self.shortcut.is_idle()
    }

    pub fn level(&self) -> Option<f32> {
        self.active.as_ref().filter(|a| a.confirmed).map(|a| a.capture.level())
    }

    pub fn page(&self) -> Option<PageDictation> {
        if self.phase == Phase::Idle {
            return None;
        }
        let secs = self.active.as_ref().map_or(0, |a| a.capture.started.elapsed().as_secs());
        Some(PageDictation { phase: self.phase.word(), timer: format!("{:02}:{:02}", secs / 60, secs % 60) })
    }

    pub fn info(&self, cfg: &Config) -> PageDictationInfo {
        let d = &cfg.dictation;
        PageDictationInfo {
            enabled: d.enabled,
            listening: self.tap_running,
            key: Self::trigger(cfg).label().to_string(),
            mode: d.active_mode().name,
            modes: d.mode_names(),
            vocabulary: d.vocabulary.clone(),
            replacements: d.replacements.len(),
        }
    }

    /// The history for the window, newest first, as JSON.
    pub fn history_json(&self) -> String {
        let entries = self.history.load();
        let items: Vec<WindowItem> = entries
            .iter()
            .take(WINDOW_ITEMS)
            .map(|e| WindowItem {
                id: &e.id,
                at: e.at.format("%d-%m-%Y %H:%M").to_string(),
                mode: &e.mode,
                app: &e.app,
                text: &e.text,
                raw: &e.raw,
                secs: e.duration_ms.div_ceil(1000),
                model: e.model.as_deref(),
            })
            .collect();
        serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string())
    }

    pub fn copy(&self, id: &str) {
        if let Some(e) = self.history.get(id) {
            macos::copy_text(&e.text);
        }
    }

    /// Paste a past dictation into the app that was in front of the window.
    pub fn paste_again(&self, id: &str, cfg: &Arc<Config>) {
        let Some(e) = self.history.get(id) else { return };
        macos::yield_focus();
        let _ = self.worker.send(Job::Paste {
            text: e.text,
            after: Duration::from_millis(350),
            cfg: cfg.clone(),
        });
    }

    /// The pill's stop button.
    pub fn stop_from_ui(&mut self, cfg: &Arc<Config>) {
        if let Some(action) = self.shortcut.stop_from_ui() {
            self.act(action, cfg);
        }
    }

    /// Drain keys and worker events. Returns true when what the pill or the
    /// window shows changed.
    pub fn tick(&mut self, cfg: &Arc<Config>) -> bool {
        let before = self.phase;
        if cfg.dictation.enabled {
            self.ensure_tap(cfg);
        } else if self.active.is_some() {
            // Turned off mid-dictation: the keys are ignored from now on, so
            // nothing else would ever close the microphone.
            self.shortcut.reset();
            self.act(Action::Cancel, cfg);
        }
        while let Ok((key, at)) = self.key_rx.try_recv() {
            if !cfg.dictation.enabled {
                continue;
            }
            let now = self.ms(at);
            if let Some(action) = self.shortcut.on_event(key, now) {
                self.act(action, cfg);
            }
        }
        if let Some(action) = self.shortcut.tick(self.ms(Instant::now())) {
            self.act(action, cfg);
        }
        if self.shortcut.is_idle() {
            macos::ARMED.store(false, Ordering::Release);
        }
        while let Ok(event) = self.events.try_recv() {
            self.on_worker(event);
        }
        before != self.phase || self.phase == Phase::Listening
    }

    fn ensure_tap(&mut self, cfg: &Config) {
        if self.tap_running || self.last_tap_try.is_some_and(|t| t.elapsed() < TAP_RETRY) {
            return;
        }
        self.last_tap_try = Some(Instant::now());
        let tx = self.key_tx.clone();
        let wake = self.wake.clone();
        match macos::start_tap(tx, move || wake()) {
            Ok(()) => {
                self.tap_running = true;
                println!("[stt-md] dictation: listening for {}", Self::trigger(cfg).label());
            }
            Err(e) => {
                if !self.asked_input_monitoring {
                    self.asked_input_monitoring = true;
                    eprintln!("[stt-md] dictation shortcut unavailable: {e:#}");
                    macos::request_input_monitoring();
                    notifications::dictation_needs_input_monitoring(Self::trigger(cfg).label());
                }
            }
        }
    }

    fn act(&mut self, action: Action, cfg: &Arc<Config>) {
        match action {
            Action::Begin => {
                // The app in front now is where the text goes, whatever is in
                // front when it is done.
                let (context, pid) = macos::frontmost(cfg.dictation.send_selected_text);
                match Capture::start() {
                    Ok(capture) => {
                        self.active = Some(Active { capture, context, pid, confirmed: false });
                        let _ = self.worker.send(Job::Warm(cfg.clone()));
                    }
                    Err(e) => {
                        self.shortcut.reset();
                        eprintln!("[stt-md] dictation: mic did not start: {e:#}");
                        notifications::dictation_failed(&format!("No se pudo abrir el micrófono: {e:#}"));
                    }
                }
            }
            Action::Confirm => {
                if let Some(active) = self.active.as_mut() {
                    active.confirmed = true;
                    self.phase = Phase::Listening;
                }
            }
            Action::Discard | Action::Cancel => {
                if let Some(active) = self.active.take() {
                    drop(active.capture.finish());
                    if action == Action::Cancel {
                        println!("[stt-md] dictation cancelled");
                    }
                }
                self.phase = Phase::Idle;
            }
            Action::Stop => {
                let Some(active) = self.active.take() else {
                    self.phase = Phase::Idle;
                    return;
                };
                let released = Instant::now();
                let sample_rate = active.capture.sample_rate;
                let samples = active.capture.finish();
                let at = Local::now();
                let run = Run {
                    id: new_id(at),
                    at,
                    samples,
                    sample_rate,
                    context: active.context,
                    target_pid: active.pid,
                    mode: cfg.dictation.active_mode(),
                    cfg: cfg.clone(),
                    released,
                };
                self.phase = Phase::Transcribing;
                let _ = self.worker.send(Job::Run(Box::new(run)));
            }
        }
    }

    fn on_worker(&mut self, event: Event) {
        let listening = self.active.as_ref().is_some_and(|a| a.confirmed);
        let settle = |phase: Phase| if listening { Phase::Listening } else { phase };
        match event {
            Event::Polishing => self.phase = settle(Phase::Polishing),
            Event::Done { outcome, .. } => {
                self.phase = settle(Phase::Idle);
                self.history_changed = true;
                if outcome == PasteOutcome::LeftOnPasteboard {
                    notifications::dictation_on_pasteboard();
                }
            }
            Event::Pasted(outcome) => {
                if outcome == PasteOutcome::LeftOnPasteboard {
                    notifications::dictation_on_pasteboard();
                }
            }
            Event::Empty => self.phase = settle(Phase::Idle),
            Event::Failed(e) => {
                self.phase = settle(Phase::Idle);
                eprintln!("[stt-md] dictation failed: {e}");
                notifications::dictation_failed(&e);
            }
        }
    }
}
