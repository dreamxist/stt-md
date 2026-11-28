//! The app window: everything the menubar does, with room to read it.
//!
//! The page is plain HTML in `ui/index.html`. Rust pushes the whole state to
//! it as JSON on every redraw, and the page answers with one short message per
//! click through `window.ipc.postMessage`.

use chrono::Datelike;
use serde::Serialize;
use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};
use wry::http::Request;
use wry::{WebView, WebViewBuilder};

use stt_md::history::HistoryEntry;
use stt_md::jobs::Job;
use stt_md::recording::CaptureMode;
use stt_md::usage::month_short_es;

use super::menu::Action;

const PAGE: &str = include_str!("ui/index.html");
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
    Retry(usize),
    ShowNotesFolder,
    EditConfig,
    OpenLog,
    ShowRecordings,
    ConfigureKey,
    RemoveKey,
    Close,
    Quit,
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
            ("retry", Some(_)) => Self::Retry(index()?),
            ("notes_folder", None) => Self::ShowNotesFolder,
            ("config", None) => Self::EditConfig,
            ("log", None) => Self::OpenLog,
            ("recordings", None) => Self::ShowRecordings,
            ("key", None) => Self::ConfigureKey,
            ("remove_key", None) => Self::RemoveKey,
            ("close", None) => Self::Close,
            ("quit", None) => Self::Quit,
            _ => return None,
        })
    }

    /// The menu action this click stands for, so the window and the menu run
    /// the same code. `recent` and `failed` are the lists the page was last
    /// given; a position outside them is a click on a row that is gone.
    /// `Ready` and `Close` are about the window itself and have no action.
    pub fn action(self, recent: &[HistoryEntry], failed: &[Job]) -> Option<Action> {
        Some(match self {
            Self::Ready | Self::Close => return None,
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
        }
    }
}

impl PageState {
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "null".to_string())
    }
}

pub struct AppWindow {
    // Before the window: fields drop in order, and the webview has to leave
    // its window while the window still exists.
    webview: WebView,
    window: Window,
}

impl AppWindow {
    /// `on_message` runs on the main thread for every message the page sends.
    pub fn open(
        target: &EventLoopWindowTarget<()>,
        on_message: impl Fn(String) + 'static,
    ) -> anyhow::Result<Self> {
        let window = WindowBuilder::new()
            .with_title("stt-md")
            .with_inner_size(LogicalSize::new(440.0, 720.0))
            .with_min_inner_size(LogicalSize::new(380.0, 520.0))
            .build(target)?;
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

    pub fn focus(&self) {
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
    }

    /// Hands the page the state as it stands now. A page still loading has no
    /// `sttRender` yet; it asks with `ready` once it does. A state that fails
    /// to serialize arrives as `null` and is skipped by the same guard.
    pub fn push(&self, state: &PageState) {
        let script = format!(
            "(s => s && window.sttRender && window.sttRender(s))({});",
            state.to_json()
        );
        if let Err(e) = self.webview.evaluate_script(&script) {
            eprintln!("[stt-md] could not update the window: {e}");
        }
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
        }
    }

    #[test]
    fn the_state_has_the_shape_the_page_reads() {
        let json: serde_json::Value = serde_json::from_str(&sample_state().to_json()).unwrap();
        let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        let mut expected = vec![
            "version", "recording", "timer", "source", "hotkey", "mode", "video_supported", "processing",
            "failed", "recent", "summary", "spend", "has_key", "recordings",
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
            "quit",
        ] {
            assert!(PAGE.contains(&format!("'{word}'")), "the page never sends «{word}»");
            assert!(UiCommand::parse(word).is_some(), "«{word}» does not parse");
        }
    }
}
