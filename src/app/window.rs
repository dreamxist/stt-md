//! The app window: everything the menubar does, with room to read it.
//!
//! The page is plain HTML in `ui/index.html`. Rust pushes the whole state to
//! it as JSON on every redraw, and the page answers with one short message per
//! click through `window.ipc.postMessage`.

use std::path::{Path, PathBuf};

use chrono::Datelike;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send, sel};
use serde::Serialize;
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event_loop::EventLoopWindowTarget;
use tao::platform::macos::{WindowBuilderExtMacOS, WindowExtMacOS};
use tao::window::{Window, WindowBuilder, WindowId};
use wry::http::Request;
use wry::{WebView, WebViewBuilder};

use stt_md::history::HistoryEntry;
use stt_md::jobs::Job;
use stt_md::paths;
use stt_md::recording::CaptureMode;
use stt_md::usage::month_short_es;

use super::menu::Action;

const PAGE: &str = include_str!("ui/index.html");
const PILL_PAGE: &str = include_str!("ui/pill.html");
const GRAFITO: (u8, u8, u8, u8) = (0x1D, 0x1F, 0x22, 0xFF);
const DEFAULT_SIZE: (f64, f64) = (860.0, 600.0);
const MIN_SIZE: (f64, f64) = (720.0, 480.0);
const PILL_SIZE: (f64, f64) = (232.0, 44.0);
/// How far the pill sits from the bottom of the screen.
const PILL_MARGIN: f64 = 96.0;
const SUMMARY_CHARS: usize = 1500;
const SNIPPET_CHARS: usize = 160;
/// How long starting the capture may take before the meeting is timestamped.
const RECORDING_LEAD_SECS: i64 = 5;
const CAL: (u8, u8, u8, u8) = (0xFA, 0xFA, 0xF8, 0xFF);

/// What a click in the window asks for. Notes and failed meetings travel as
/// their position in the list the page was last given.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCommand {
    /// The page loaded and wants the state.
    Ready,
    Toggle,
    SetCaptureMode(CaptureMode),
    OpenNote(usize),
    /// Show the note's file in Finder.
    NoteFolder(usize),
    /// Show the meeting's recording in Finder.
    NoteRecording(usize),
    Retry(usize),
    ShowNotesFolder,
    EditConfig,
    OpenLog,
    ShowRecordings,
    ConfigureKey,
    RemoveKey,
    Close,
    Quit,
    /// From the pill: bring up the app window.
    Show,
    /// A press on the part of the page that stands in for the title bar.
    Drag,
}

impl UiCommand {
    pub fn parse(message: &str) -> Option<Self> {
        let (word, arg) = match message.trim().split_once(':') {
            Some((word, arg)) => (word, Some(arg)),
            None => (message.trim(), None),
        };
        let index = || arg.and_then(|a| a.parse::<usize>().ok());
        Some(match (word, arg) {
            ("ready", None) => Self::Ready,
            ("toggle", None) => Self::Toggle,
            ("mode", Some(mode)) => Self::SetCaptureMode(CaptureMode::parse(mode)?),
            ("note", Some(_)) => Self::OpenNote(index()?),
            ("note_folder", Some(_)) => Self::NoteFolder(index()?),
            ("note_recording", Some(_)) => Self::NoteRecording(index()?),
            ("retry", Some(_)) => Self::Retry(index()?),
            ("notes_folder", None) => Self::ShowNotesFolder,
            ("config", None) => Self::EditConfig,
            ("log", None) => Self::OpenLog,
            ("recordings", None) => Self::ShowRecordings,
            ("key", None) => Self::ConfigureKey,
            ("remove_key", None) => Self::RemoveKey,
            ("close", None) => Self::Close,
            ("quit", None) => Self::Quit,
            ("show", None) => Self::Show,
            ("drag", None) => Self::Drag,
            _ => return None,
        })
    }

    /// The menu action this click stands for, so the window and the menu run
    /// the same code. `recent` and `failed` are the lists the page was last
    /// given; a position outside them is a click on a row that is gone.
    /// `Ready`, `Close` and `Drag` are about the window itself and have no
    /// action.
    pub fn action(self, recent: &[HistoryEntry], failed: &[Job]) -> Option<Action> {
        Some(match self {
            Self::Ready | Self::Close | Self::Drag => return None,
            Self::Show => Action::ShowWindow,
            Self::NoteFolder(i) => Action::Reveal(recent.get(i)?.note_path.clone()),
            Self::NoteRecording(i) => {
                Action::Reveal(recording_for(&paths::recordings_dir(), recent.get(i)?)?)
            }
            Self::Toggle => Action::Toggle,
            Self::SetCaptureMode(mode) => Action::SetCaptureMode(mode),
            Self::OpenNote(i) => Action::OpenNote(recent.get(i)?.note_path.clone()),
            Self::Retry(i) => Action::Retry(failed.get(i)?.clone()),
            Self::ShowNotesFolder => Action::ShowNotesFolder,
            Self::EditConfig => Action::EditConfig,
            Self::OpenLog => Action::OpenLog,
            Self::ShowRecordings => Action::ShowRecordings,
            Self::ConfigureKey => Action::ConfigureKey,
            Self::RemoveKey => Action::RemoveKey,
            Self::Quit => Action::Quit,
        })
    }
}

/// Everything the page draws. It is sent whole on every push, so the page
/// keeps no state of its own and a reload shows the truth.
#[derive(Debug, Clone, Serialize)]
pub struct PageState {
    pub version: &'static str,
    pub recording: bool,
    pub timer: String,
    /// What is being captured ("mic + sistema"); empty when idle.
    pub source: String,
    pub hotkey: Option<String>,
    pub mode: &'static str,
    pub video_supported: bool,
    pub processing: Option<String>,
    pub failed: Vec<PageFailed>,
    pub recent: Vec<PageNote>,
    pub summary: String,
    pub spend: String,
    pub has_key: bool,
    /// Size of the recordings folder, as text ("1,2 GB").
    pub recordings: String,
    /// Microphone level right now, 0 to 1.
    pub level: f32,
    /// Whether the floating pill is turned on in the config.
    pub pill: bool,
    pub keep_days: Option<u32>,
    pub notes_dir: String,
}

impl PageState {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "null".to_string())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PageFailed {
    pub label: String,
}

impl From<&Job> for PageFailed {
    fn from(job: &Job) -> Self {
        Self { label: job.label() }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct PageNote {
    pub title: String,
    pub when: String,
    pub minutes: i64,
    /// First line of the note's summary, for the list.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub snippet: String,
    /// The note's «Resumen» section, for the detail view.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_recording: bool,
}

impl From<&HistoryEntry> for PageNote {
    fn from(entry: &HistoryEntry) -> Self {
        Self {
            title: entry.title.clone(),
            when: format!(
                "{} {} {}",
                entry.at.day(),
                month_short_es(entry.at.date_naive()),
                entry.at.format("%H:%M")
            ),
            minutes: entry.duration_min,
            snippet: String::new(),
            summary: String::new(),
            has_recording: false,
        }
    }
}

impl PageNote {
    /// The row with what only the disk knows: the summary written in the
    /// note and whether its recording is still around. Called when the list
    /// changes, not on every redraw.
    pub fn read(entry: &HistoryEntry, recordings: &Path) -> Self {
        let summary = std::fs::read_to_string(&entry.note_path)
            .map(|text| summary_of(&text))
            .unwrap_or_default();
        Self {
            snippet: snippet_of(&summary),
            summary,
            has_recording: recording_for(recordings, entry).is_some(),
            ..Self::from(entry)
        }
    }
}

/// The text under the note's «## Resumen» heading, up to the next section.
fn summary_of(note: &str) -> String {
    let body: Vec<&str> = note
        .lines()
        .skip_while(|l| l.trim() != "## Resumen")
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .collect();
    body.join("\n").trim().chars().take(SUMMARY_CHARS).collect()
}

fn snippet_of(summary: &str) -> String {
    summary
        .lines()
        .map(|l| l.trim().trim_start_matches(['-', '*', '#', ' ']))
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .replace("**", "")
        .chars()
        .take(SNIPPET_CHARS)
        .collect()
}

/// The recording of a meeting, if it is still on disk: its video, which the
/// note pipeline moves next to the note, else the microphone track in the
/// recordings folder. Files there are named after the second the capture
/// started, which is a moment before the meeting's own start time is taken.
pub fn recording_for(recordings: &Path, entry: &HistoryEntry) -> Option<PathBuf> {
    placed_video(&entry.note_path).or_else(|| {
        (0..=RECORDING_LEAD_SECS).find_map(|back| {
            let base = (entry.at - chrono::Duration::seconds(back))
                .format("%Y-%m-%d-%H%M%S")
                .to_string();
            [".mp4", "-mic.wav", ".wav"]
                .iter()
                .map(|suffix| recordings.join(format!("{base}{suffix}")))
                .find(|path| path.exists())
        })
    })
}

/// The video named in the note's front matter. Its path is relative to the
/// folder the notes hang from, which is one of the note's ancestors.
fn placed_video(note: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(note).ok()?;
    let rel = video_of(&text)?;
    note.ancestors().skip(1).map(|dir| dir.join(&rel)).find(|path| path.is_file())
}

fn video_of(note: &str) -> Option<String> {
    let mut lines = note.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let value = lines
        .take_while(|l| l.trim() != "---")
        .find_map(|l| l.strip_prefix("video: "))?
        .trim();
    let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value);
    let value = value.replace("\\\"", "\"").replace("\\\\", "\\");
    (!value.is_empty()).then_some(value)
}

/// Top-left corner that centres a window on a screen, all in points.
fn centred(screen_at: (f64, f64), screen: (f64, f64), window: (f64, f64)) -> (f64, f64) {
    (
        screen_at.0 + ((screen.0 - window.0) / 2.0).max(0.0),
        screen_at.1 + ((screen.1 - window.1) / 2.0).max(0.0),
    )
}

/// "860 600", as the window size is kept between launches.
fn parse_size(text: &str) -> Option<(f64, f64)> {
    let mut parts = text.split_whitespace().map(|p| p.parse::<f64>().ok());
    let (w, h) = (parts.next()??, parts.next()??);
    (w.is_finite() && h.is_finite()).then(|| (w.max(MIN_SIZE.0), h.max(MIN_SIZE.1)))
}

/// Position and size in points of the screen the pointer is on, falling back
/// to the main one.
fn pointer_screen(target: &EventLoopWindowTarget<()>) -> Option<((f64, f64), (f64, f64))> {
    // tao reports the pointer scaled by the main screen's factor; CoreGraphics
    // looks screens up in points.
    let main_scale = target.primary_monitor().map_or(1.0, |m| m.scale_factor());
    let monitor = target
        .cursor_position()
        .ok()
        .and_then(|p| target.monitor_from_point(p.x / main_scale, p.y / main_scale))
        .or_else(|| target.primary_monitor())?;
    let scale = monitor.scale_factor();
    let at = monitor.position().to_logical::<f64>(scale);
    let size = monitor.size().to_logical::<f64>(scale);
    Some(((at.x, at.y), (size.width, size.height)))
}

/// Brings the app to the front. `show` usually comes from another process
/// (the CLI, or a second copy opened from Spotlight), and since macOS 14 an
/// app in the background is only activated through `activate`. The older
/// call stays for the systems before it and as a second ask: it costs
/// nothing when the first one worked.
fn activate_app() {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let cooperative: bool = msg_send![app, respondsToSelector: sel!(activate)];
        if cooperative {
            let _: () = msg_send![app, activate];
        }
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
    }
}

pub struct AppWindow {
    // Before the window: fields drop in order, and the webview has to leave
    // its window while the window still exists.
    webview: WebView,
    window: Window,
}

impl AppWindow {
    /// Builds the window hidden, centred on the screen with the pointer, at
    /// the size it was last left at. [`Self::present`] shows it.
    /// `on_message` runs on the main thread for every message the page sends.
    pub fn open(
        target: &EventLoopWindowTarget<()>,
        on_message: impl Fn(String) + 'static,
    ) -> anyhow::Result<Self> {
        let size = std::fs::read_to_string(paths::window_size_file())
            .ok()
            .and_then(|text| parse_size(&text))
            .unwrap_or(DEFAULT_SIZE);
        let mut builder = WindowBuilder::new()
            .with_title("stt-md")
            .with_inner_size(LogicalSize::new(size.0, size.1))
            .with_min_inner_size(LogicalSize::new(MIN_SIZE.0, MIN_SIZE.1))
            // Shown once the page is attached and the frame is final: a
            // window ordered front while it was still being put together is
            // what came up off screen.
            .with_visible(false)
            // The page draws under the title bar; the sidebar leaves room
            // for the traffic lights.
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true);
        if let Some((at, screen)) = pointer_screen(target) {
            let (x, y) = centred(at, screen, size);
            builder = builder.with_position(LogicalPosition::new(x, y));
        }
        let window = builder.build(target)?;
        let webview = WebViewBuilder::new()
            .with_html(PAGE)
            .with_background_color(CAL)
            .with_ipc_handler(move |request: Request<String>| on_message(request.into_body()))
            .build(&window)?;
        Ok(Self { webview, window })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    /// Puts the window on screen, in front and key, and the app with it.
    pub fn present(&self) {
        self.window.set_minimized(false);
        self.window.set_visible(true);
        // Also when the app does not get to be the active one: the window
        // still has to be seen.
        unsafe {
            let ns_window = self.window.ns_window() as *mut AnyObject;
            let _: () = msg_send![ns_window, orderFrontRegardless];
        }
        activate_app();
        self.window.set_focus();
    }

    /// Where the window ended up, for the log.
    pub fn frame_line(&self) -> String {
        let scale = self.window.scale_factor();
        let at = self
            .window
            .outer_position()
            .map(|p| p.to_logical::<f64>(scale))
            .unwrap_or(LogicalPosition::new(f64::NAN, f64::NAN));
        let size = self.window.outer_size().to_logical::<f64>(scale);
        let screen = self
            .window
            .current_monitor()
            .and_then(|m| m.name())
            .unwrap_or_else(|| "?".to_string());
        format!(
            "{:.0}x{:.0} at {:.0},{:.0} on «{screen}» (scale {scale}, visible {}, key {})",
            size.width,
            size.height,
            at.x,
            at.y,
            self.window.is_visible(),
            self.window.is_focused(),
        )
    }

    /// Remembers the size for the next time the window opens.
    pub fn save_size(&self) {
        let size = self.window.inner_size().to_logical::<f64>(self.window.scale_factor());
        let _ = std::fs::write(
            paths::window_size_file(),
            format!("{:.0} {:.0}", size.width, size.height),
        );
    }

    /// The page has no title bar of its own to grab; it asks for this.
    pub fn drag(&self) {
        let _ = self.window.drag_window();
    }

    /// Hands the page the state as it stands now. A page still loading has no
    /// `sttRender` yet; it asks with `ready` once it does. A state that fails
    /// to serialize arrives as `null` and is skipped by the same guard.
    pub fn push(&self, state: &PageState) {
        push_state(&self.webview, state);
    }

    /// Only the microphone level, between two full states, so the meter
    /// moves without redrawing the page.
    pub fn level(&self, level: f32) {
        push_level(&self.webview, level);
    }
}

fn push_state(webview: &WebView, state: &PageState) {
    let script = format!(
        "(s => s && window.sttRender && window.sttRender(s))({});",
        state.to_json()
    );
    if let Err(e) = webview.evaluate_script(&script) {
        eprintln!("[stt-md] could not update the window: {e}");
    }
}

fn push_level(webview: &WebView, level: f32) {
    let level = if level.is_finite() { level.clamp(0.0, 1.0) } else { 0.0 };
    let _ = webview.evaluate_script(&format!("window.sttLevel && window.sttLevel({level});"));
}

/// The floating pill: timer, level and a stop button while a meeting is
/// being recorded and the app window is closed.
pub struct Pill {
    // Same order as `AppWindow`, for the same reason.
    webview: WebView,
    window: Window,
}

impl Pill {
    pub fn open(
        target: &EventLoopWindowTarget<()>,
        on_message: impl Fn(String) + 'static,
    ) -> anyhow::Result<Self> {
        let mut builder = WindowBuilder::new()
            .with_title("stt-md")
            .with_inner_size(LogicalSize::new(PILL_SIZE.0, PILL_SIZE.1))
            .with_resizable(false)
            .with_decorations(false)
            .with_always_on_top(true)
            .with_visible_on_all_workspaces(true)
            // It must not take the keyboard from the meeting.
            .with_focused(false)
            .with_visible(false);
        if let Some((at, screen)) = pointer_screen(target) {
            let (x, _) = centred(at, screen, PILL_SIZE);
            let y = at.1 + screen.1 - PILL_SIZE.1 - PILL_MARGIN;
            builder = builder.with_position(LogicalPosition::new(x, y));
        }
        let window = builder.build(target)?;
        let webview = WebViewBuilder::new()
            .with_html(PILL_PAGE)
            .with_background_color(GRAFITO)
            .with_ipc_handler(move |request: Request<String>| on_message(request.into_body()))
            .build(&window)?;
        // Ordered front without activating: the app in front stays in front.
        unsafe {
            let ns_window = window.ns_window() as *mut AnyObject;
            let _: () = msg_send![ns_window, orderFrontRegardless];
        }
        Ok(Self { webview, window })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn drag(&self) {
        let _ = self.window.drag_window();
    }

    pub fn push(&self, state: &PageState) {
        push_state(&self.webview, state);
    }

    pub fn level(&self, level: f32) {
        push_level(&self.webview, level);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, TimeZone};
    use std::path::PathBuf;

    fn note(title: &str) -> HistoryEntry {
        HistoryEntry {
            at: Local.with_ymd_and_hms(2026, 11, 10, 17, 5, 0).unwrap(),
            title: title.to_string(),
            note_path: PathBuf::from(format!("/notas/{title}.md")),
            duration_min: 32,
            model: None,
        }
    }

    fn failed_job(minute: u32) -> Job {
        let at = Local.with_ymd_and_hms(2026, 11, 10, 9, minute, 0).unwrap();
        Job::for_recording(at, PathBuf::from("/grabaciones/mic.wav"), None, None)
    }

    fn sample_state() -> PageState {
        PageState {
            version: "0.5.0",
            recording: true,
            timer: "12:34".to_string(),
            source: "mic + sistema".to_string(),
            hotkey: Some("⌃⌥⌘R".to_string()),
            mode: CaptureMode::AudioVideo.word(),
            video_supported: true,
            processing: None,
            failed: vec![PageFailed::from(&failed_job(3))],
            recent: vec![PageNote::from(&note("Seguimiento semanal"))],
            summary: "Resumen: local (modelo)".to_string(),
            spend: "Gasto Gemini nov: US$0,00 · 0 resúmenes".to_string(),
            has_key: false,
            recordings: "1,2 GB".to_string(),
            level: 0.25,
            pill: false,
            keep_days: None,
            notes_dir: "/notas".to_string(),
        }
    }

    #[test]
    fn the_state_has_the_shape_the_page_reads() {
        let json: serde_json::Value = serde_json::from_str(&sample_state().to_json()).unwrap();
        let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        let mut expected = vec![
            "version", "recording", "timer", "source", "hotkey", "mode", "video_supported", "processing",
            "failed", "recent", "summary", "spend", "has_key", "recordings", "level", "pill", "keep_days",
            "notes_dir",
        ];
        expected.sort_unstable();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, expected);
        for key in keys {
            assert!(PAGE.contains(&format!("s.{key}")), "the page never reads «{key}»");
        }

        assert_eq!(json["recording"], true);
        assert_eq!(json["timer"], "12:34");
        assert_eq!(json["mode"], "audio_video");
        assert_eq!(json["hotkey"], "⌃⌥⌘R");
        // Nothing in the queue is `null`, which the page reads as "no line".
        assert!(json["processing"].is_null());
        assert_eq!(json["failed"], serde_json::json!([{ "label": "10 nov 09:03" }]));
        assert_eq!(
            json["recent"],
            serde_json::json!([{ "title": "Seguimiento semanal", "when": "10 nov 17:05", "minutes": 32 }])
        );
    }

    #[test]
    fn positions_map_to_the_rows_the_page_was_given() {
        let recent = [note("primera"), note("segunda")];
        let failed = [failed_job(1), failed_job(2)];

        match UiCommand::OpenNote(1).action(&recent, &failed) {
            Some(Action::OpenNote(path)) => assert_eq!(path, recent[1].note_path),
            other => panic!("unexpected {other:?}"),
        }
        match UiCommand::Retry(0).action(&recent, &failed) {
            Some(Action::Retry(job)) => assert_eq!(job, failed[0]),
            other => panic!("unexpected {other:?}"),
        }
        // A row that went away between the push and the click.
        assert!(UiCommand::OpenNote(2).action(&recent, &failed).is_none());
        assert!(UiCommand::Retry(2).action(&recent, &failed).is_none());
        assert!(UiCommand::OpenNote(0).action(&[], &[]).is_none());
        assert!(UiCommand::Retry(0).action(&[], &[]).is_none());
    }

    #[test]
    fn every_other_click_is_a_menu_action() {
        let (recent, failed) = ([note("a")], [failed_job(1)]);
        assert!(matches!(UiCommand::Toggle.action(&recent, &failed), Some(Action::Toggle)));
        assert!(matches!(
            UiCommand::SetCaptureMode(CaptureMode::AudioVideo).action(&recent, &failed),
            Some(Action::SetCaptureMode(CaptureMode::AudioVideo))
        ));
        assert!(matches!(UiCommand::Quit.action(&recent, &failed), Some(Action::Quit)));
        // These two are about the window, not the app.
        assert!(UiCommand::Ready.action(&recent, &failed).is_none());
        assert!(UiCommand::Close.action(&recent, &failed).is_none());
        assert!(UiCommand::Drag.action(&recent, &failed).is_none());
        assert!(matches!(UiCommand::Show.action(&recent, &failed), Some(Action::ShowWindow)));
    }

    #[test]
    fn a_note_row_reveals_its_file() {
        let recent = [note("primera"), note("segunda")];
        match UiCommand::NoteFolder(1).action(&recent, &[]) {
            Some(Action::Reveal(path)) => assert_eq!(path, recent[1].note_path),
            other => panic!("unexpected {other:?}"),
        }
        assert!(UiCommand::NoteFolder(2).action(&recent, &[]).is_none());
        assert_eq!(UiCommand::parse("note_folder:1"), Some(UiCommand::NoteFolder(1)));
        assert_eq!(UiCommand::parse("note_recording:0"), Some(UiCommand::NoteRecording(0)));
        assert_eq!(UiCommand::parse("note_recording:x"), None);
        assert_eq!(UiCommand::parse("show"), Some(UiCommand::Show));
        assert_eq!(UiCommand::parse("drag"), Some(UiCommand::Drag));
    }

    #[test]
    fn the_summary_is_the_section_under_its_heading() {
        let text = "---\nsource: stt-md\n---\n\n# Título\n\n## Resumen\n\n- **Primer** punto.\n- Segundo.\n\n## Decisiones\n\n- Una.\n";
        let summary = summary_of(text);
        assert_eq!(summary, "- **Primer** punto.\n- Segundo.");
        assert_eq!(snippet_of(&summary), "Primer punto.");
        assert_eq!(summary_of("# Sin secciones\n\ntexto"), "");
        assert_eq!(snippet_of(""), "");
    }

    #[test]
    fn a_row_carries_what_the_disk_knows() {
        let dir = std::env::temp_dir().join(format!("stt-md-window-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut entry = note("con resumen");
        entry.note_path = dir.join("nota.md");
        std::fs::write(&entry.note_path, "# T\n\n## Resumen\n\nSe acordó el plan.\n\n## Personas\n").unwrap();

        let bare = PageNote::read(&entry, &dir);
        assert_eq!(bare.snippet, "Se acordó el plan.");
        assert!(!bare.has_recording);
        assert_eq!(recording_for(&dir, &entry), None);

        // The microphone track, then the video once there is one.
        let mic = dir.join("2026-11-10-170500-mic.wav");
        std::fs::write(&mic, b"").unwrap();
        assert_eq!(recording_for(&dir, &entry), Some(mic));
        let video = dir.join("2026-11-10-170500.mp4");
        std::fs::write(&video, b"").unwrap();
        assert_eq!(recording_for(&dir, &entry), Some(video));
        // Named a couple of seconds before the meeting's start time.
        let mut later = entry.clone();
        later.at = entry.at + chrono::Duration::seconds(2);
        assert!(recording_for(&dir, &later).is_some());
        later.at = entry.at + chrono::Duration::seconds(30);
        assert_eq!(recording_for(&dir, &later), None);

        let json = serde_json::to_value(PageNote::read(&entry, &dir)).unwrap();
        assert_eq!(json["snippet"], "Se acordó el plan.");
        assert_eq!(json["summary"], "Se acordó el plan.");
        assert_eq!(json["has_recording"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_video_moved_next_to_the_note_is_the_recording() {
        let root = std::env::temp_dir().join(format!("stt-md-video-{}", std::process::id()));
        let meetings = root.join("Reuniones/2026");
        std::fs::create_dir_all(meetings.join("attachments")).unwrap();
        let video = meetings.join("attachments/reunion.mp4");
        std::fs::write(&video, b"").unwrap();
        let mut entry = note("con video");
        entry.note_path = meetings.join("nota.md");
        std::fs::write(
            &entry.note_path,
            "---\nduration_min: 3\nvideo: \"Reuniones/2026/attachments/reunion.mp4\"\n---\n\n# T\n",
        )
        .unwrap();
        // Nothing left in the recordings folder, as after the retention sweep.
        let recordings = root.join("grabaciones");
        assert_eq!(recording_for(&recordings, &entry), Some(video.clone()));

        std::fs::remove_file(&video).unwrap();
        assert_eq!(recording_for(&recordings, &entry), None);
        assert_eq!(video_of("# sin front matter\nvideo: \"x.mp4\"\n"), None);
        assert_eq!(video_of("---\nvideo: \"a \\\"b\\\".mp4\"\n---\n").as_deref(), Some("a \"b\".mp4"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_window_opens_in_the_middle_of_its_screen() {
        assert_eq!(centred((0.0, 0.0), (1512.0, 982.0), (860.0, 600.0)), (326.0, 191.0));
        // A second screen to the left of the main one.
        assert_eq!(centred((-1920.0, 0.0), (1920.0, 1080.0), (860.0, 600.0)), (-1390.0, 240.0));
        // A screen smaller than the window: its corner, never off it.
        assert_eq!(centred((0.0, 0.0), (800.0, 500.0), (860.0, 600.0)), (0.0, 0.0));
    }

    #[test]
    fn the_saved_size_is_read_back() {
        assert_eq!(parse_size("900 640\n"), Some((900.0, 640.0)));
        assert_eq!(parse_size("100 100"), Some(MIN_SIZE));
        assert_eq!(parse_size("900"), None);
        assert_eq!(parse_size("ancho alto"), None);
        assert_eq!(parse_size("NaN 600"), None);
    }

    #[test]
    fn page_messages_become_commands() {
        assert_eq!(UiCommand::parse("ready"), Some(UiCommand::Ready));
        assert_eq!(UiCommand::parse("toggle\n"), Some(UiCommand::Toggle));
        assert_eq!(
            UiCommand::parse("mode:audio_video"),
            Some(UiCommand::SetCaptureMode(CaptureMode::AudioVideo))
        );
        assert_eq!(UiCommand::parse("mode:audio"), Some(UiCommand::SetCaptureMode(CaptureMode::Audio)));
        assert_eq!(UiCommand::parse("note:3"), Some(UiCommand::OpenNote(3)));
        assert_eq!(UiCommand::parse("retry:0"), Some(UiCommand::Retry(0)));
        assert_eq!(UiCommand::parse("close"), Some(UiCommand::Close));
    }

    #[test]
    fn anything_else_is_ignored() {
        assert_eq!(UiCommand::parse("note:-1"), None);
        assert_eq!(UiCommand::parse("note"), None);
        assert_eq!(UiCommand::parse("toggle:1"), None);
        assert_eq!(UiCommand::parse("mode:pantalla-completa"), None);
        assert_eq!(UiCommand::parse("rm -rf /"), None);
        assert_eq!(UiCommand::parse(""), None);
    }

    #[test]
    fn the_page_answers_with_words_the_parser_knows() {
        for word in [
            "ready", "toggle", "notes_folder", "config", "log", "recordings", "key", "remove_key", "close",
            "quit", "drag",
        ] {
            // Sent from a script, or named by the button that sends it.
            let sent = PAGE.contains(&format!("'{word}'"))
                || PAGE.contains(&format!("data-send=\"{word}\""));
            assert!(sent, "the page never sends «{word}»");
            assert!(UiCommand::parse(word).is_some(), "«{word}» does not parse");
        }
    }
}
