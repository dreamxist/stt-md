//! The app window: everything the menubar does, with room to read it.
//!
//! The page is plain HTML in `ui/index.html`. Rust pushes the whole state to
//! it as JSON on every redraw, and the page answers with one short message per
//! click through `window.ipc.postMessage`.

use tao::dpi::LogicalSize;
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Window, WindowBuilder, WindowId};
use wry::http::Request;
use wry::{WebView, WebViewBuilder};

use stt_md::recording::CaptureMode;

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
}

pub struct AppWindow {
    window: Window,
    webview: WebView,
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
        Ok(Self { window, webview })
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
    /// `sttRender` yet; it asks with `ready` once it does.
    pub fn push(&self, state_json: &str) {
        let script = format!("window.sttRender && window.sttRender({state_json});");
        if let Err(e) = self.webview.evaluate_script(&script) {
            eprintln!("[stt-md] could not update the window: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
