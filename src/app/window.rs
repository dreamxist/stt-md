//! The app window: everything the menubar does, with room to read it.
//!
//! The page is plain HTML in `ui/index.html`. Rust pushes the whole state to
//! it as JSON on every redraw, the lists of notes and recordings when they
//! change, and the page answers with one short message per click through
//! `window.ipc.postMessage`.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Local};
use serde::Serialize;
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event_loop::EventLoopWindowTarget;
use tao::window::{Theme, Window, WindowBuilder, WindowId};
use wry::http::Request;
use wry::{WebView, WebViewBuilder};

use stt_md::dictation::history::{Entry as Dictation, ModelStat};
use stt_md::dictation::os::Permission;
use stt_md::history::HistoryEntry;
use stt_md::jobs::Job;
use stt_md::library::{self, Recording};
use stt_md::llm::models::{Model, Preset};
use stt_md::paths;
use stt_md::recording::CaptureMode;
use stt_md::usage::month_short_es;

use super::menu::Action;

const PAGE: &str = include_str!("ui/index.html");
const PILL_PAGE: &str = include_str!("ui/pill.html");
const DICTATION_PAGE: &str = include_str!("ui/dictation.html");
/// The window of the dictation recorder: clear, and larger than the
/// capsule drawn in it, which needs room for its shadow and to grow when
/// it shows the transcript.
const DICTATION_PILL_SIZE: (f64, f64) = (440.0, 96.0);
/// How long the capsule takes to fade out before its window is put away.
pub const DICTATION_PILL_LEAVE: std::time::Duration = std::time::Duration::from_millis(200);
/// Where the pages leave room for the fonts.
const FONTS_SLOT: &str = "/*fonts*/";
// Both under the SIL Open Font License, which travels with them in
// `assets/fonts`. Cut down to the Latin the app writes and to the weights the
// pages use.
const INTER_TIGHT: &[u8] = include_bytes!("../../assets/fonts/InterTight.woff2");
const GEIST_MONO: &[u8] = include_bytes!("../../assets/fonts/GeistMono.woff2");
const DEFAULT_SIZE: (f64, f64) = (860.0, 600.0);
const MIN_SIZE: (f64, f64) = (720.0, 480.0);
const PILL_SIZE: (f64, f64) = (232.0, 44.0);
/// How far the pill sits from the bottom of the screen.
const PILL_MARGIN: f64 = 96.0;
const SUMMARY_CHARS: usize = 1500;
const SNIPPET_CHARS: usize = 160;
/// How many dictations the page is given: a year of them at the usual pace
/// would be megabytes of JSON for a list nobody scrolls that far.
const DICTATION_ROWS: usize = 2_000;
/// How long starting the capture may take before the meeting is timestamped.
const RECORDING_LEAD_SECS: i64 = 5;
// What the pages call `--fondo`, light and dark. The native windows are
// painted with it so nothing else shows before the page has drawn.
const CAL: (u8, u8, u8) = (0xFA, 0xFA, 0xF8);
const GRAFITO: (u8, u8, u8) = (0x1D, 0x1F, 0x22);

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
    /// Show a row of the recordings list in Finder.
    Recording(usize),
    /// Open the note written from a row of the recordings list.
    RecordingNote(usize),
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
    /// Leave a row of the dictation history on the pasteboard.
    DictationCopy(usize),
    /// Paste a row of the dictation history into the app it was dictated in.
    DictationPaste(usize),
    /// Use this mode for the dictations that follow.
    DictationMode(String),
    /// Open the pane of System Settings that grants a permission.
    Permission(Permission),
    /// Clean the dictations with this model of this preset from now on.
    DictationLlm(Preset, String),
    /// Paste the API key of the provider that cleans the dictations.
    DictationKey,
    /// Try the whisper model's download again.
    DownloadModel,
    /// Open the app, or not, when the user signs in (Windows).
    OpensAtLogin(bool),
    DictationRemoveKey,
    /// Send a sample through the cleanup and show the answer and its time.
    DictationTest,
    /// Show, or not, what whisper heard in the recorder while it is cleaned.
    DictationRawPill(bool),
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
            ("recording", Some(_)) => Self::Recording(index()?),
            ("recording_note", Some(_)) => Self::RecordingNote(index()?),
            ("retry", Some(_)) => Self::Retry(index()?),
            ("notes_folder", None) => Self::ShowNotesFolder,
            ("config", None) => Self::EditConfig,
            ("log", None) => Self::OpenLog,
            ("recordings", None) => Self::ShowRecordings,
            ("key", None) => Self::ConfigureKey,
            ("dictation_llm", Some(choice)) => {
                let (preset, model) = stt_md::llm::models::parse_choice(choice)?;
                Self::DictationLlm(preset, model)
            }
            ("dictation_key", None) => Self::DictationKey,
            ("download_model", None) => Self::DownloadModel,
            ("login", Some("on")) => Self::OpensAtLogin(true),
            ("login", Some("off")) => Self::OpensAtLogin(false),
            ("dictation_remove_key", None) => Self::DictationRemoveKey,
            ("dictation_test", None) => Self::DictationTest,
            ("dictation_raw_pill", Some("on")) => Self::DictationRawPill(true),
            ("dictation_raw_pill", Some("off")) => Self::DictationRawPill(false),
            ("remove_key", None) => Self::RemoveKey,
            ("close", None) => Self::Close,
            ("quit", None) => Self::Quit,
            ("show", None) => Self::Show,
            ("drag", None) => Self::Drag,
            ("dictation_copy", Some(_)) => Self::DictationCopy(index()?),
            ("dictation_paste", Some(_)) => Self::DictationPaste(index()?),
            ("dictation_mode", Some(name)) if !name.is_empty() && name.len() <= 64 => {
                Self::DictationMode(name.to_string())
            }
            ("permission", Some(which)) => Self::Permission(Permission::parse(which)?),
            _ => return None,
        })
    }

    /// The menu action this click stands for, so the window and the menu run
    /// the same code. `recent`, `failed` and `recordings` are the lists the
    /// page was last given; a position outside them is a click on a row that
    /// is gone. `Ready`, `Close` and `Drag` are about the window itself and
    /// have no action.
    pub fn action(
        self,
        recent: &[HistoryEntry],
        failed: &[Job],
        recordings: &[RecordingRow],
    ) -> Option<Action> {
        Some(match self {
            Self::Recording(i) => Action::Reveal(recordings.get(i)?.file.clone()),
            Self::RecordingNote(i) => Action::OpenNote(recordings.get(i)?.note.clone()?),
            Self::Ready | Self::Close | Self::Drag => return None,
            // About dictation, which the menu knows nothing of.
            Self::DictationCopy(_)
            | Self::DictationPaste(_)
            | Self::DictationMode(_)
            | Self::Permission(_)
            | Self::DictationLlm(..)
            | Self::DictationKey
            | Self::DictationRemoveKey
            | Self::DictationTest
            | Self::DictationRawPill(_) => {
                return None;
            }
            // About setting the app up, which the menu knows nothing of either.
            Self::DownloadModel | Self::OpensAtLogin(_) => return None,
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

/// Everything the page draws but the two long lists, which travel apart in
/// [`Library`]. It is sent whole on every push, so the page keeps no state of
/// its own and a reload shows the truth.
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
    pub summary: String,
    pub spend: String,
    pub has_key: bool,
    /// Whose key the buttons paste and remove: "Gemini", "openrouter.ai".
    pub key_provider: String,
    /// Size of the recordings folder, as text ("1,2 GB").
    pub recordings: String,
    /// Microphone level right now, 0 to 1.
    pub level: f32,
    /// Whether the floating pill is turned on in the config.
    pub pill: bool,
    pub keep_days: Option<u32>,
    pub notes_dir: String,
    pub dictation: PageDictation,
    pub permissions: PagePermissions,
    /// "macos" or "windows": what the page shows and how it words it.
    pub platform: &'static str,
    pub setup: PageSetup,
    /// Whether the app opens at sign-in; `None` where the app does not
    /// manage that itself.
    pub opens_at_login: Option<bool>,
}

/// What is still missing for the app to do its job, for the banner on the
/// first page.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PageSetup {
    /// The whisper model being downloaded, as "120 de 547 MB".
    pub downloading: Option<String>,
    pub percent: Option<u8>,
    /// Why the download stopped; it can be tried again.
    pub failed: Option<String>,
    /// The file name of the model, while it is not on disk.
    pub model: Option<String>,
    /// No API key for the model that writes the summaries.
    pub needs_key: bool,
}

/// What the «Dictado» section says about how dictation is set up.
#[derive(Debug, Clone, Serialize)]
pub struct PageDictation {
    pub enabled: bool,
    /// The key as the page names it ("⌘ derecho"); `None` when the shortcut
    /// is off.
    pub key: Option<&'static str>,
    pub mode: String,
    pub modes: Vec<String>,
    pub vocabulary: Vec<String>,
    /// How many replacements the config has.
    pub replacements: usize,
    /// File name of the whisper model dictation is using.
    pub model: String,
    /// The model the config asks for, when it is not downloaded and the
    /// meeting model is standing in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_missing: Option<String>,
    pub keep_audio_days: u32,
    /// Whether the recorder shows the transcript while it is cleaned.
    pub raw_in_pill: bool,
    pub llm: PageDictationLlm,
}

/// The model that cleans the dictations, and what the window needs to
/// change it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PageDictationLlm {
    /// "Gemini", "openrouter.ai": where the model runs. Empty when no model
    /// is configured at all.
    pub provider: String,
    pub model: String,
    /// The preset in use, when it is one: "gemini" or "openrouter".
    pub preset: Option<&'static str>,
    /// Whether `[dictation.llm]` is in the config. Without it dictation
    /// uses the model that summarizes the meetings.
    pub own: bool,
    pub takes_key: bool,
    pub has_key: bool,
    /// The model reasons before it answers and cannot be told not to.
    pub slow: bool,
    pub presets: Vec<PagePreset>,
    /// OpenRouter's models worth offering; empty until its list is read,
    /// and for good when it cannot be.
    pub models: Vec<Model>,
    /// The list could not be read: only the text field is left.
    pub models_failed: bool,
    pub stats: Vec<PageModelStat>,
    pub test: Option<PageTest>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PagePreset {
    pub word: &'static str,
    pub label: &'static str,
    /// The model the field starts with; empty when one has to be picked.
    pub model: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageModelStat {
    pub model: String,
    pub count: usize,
    /// "1,2 s"
    pub median: String,
}

impl From<&ModelStat> for PageModelStat {
    fn from(stat: &ModelStat) -> Self {
        Self { model: stat.model.clone(), count: stat.count, median: seconds_es(stat.median_ms) }
    }
}

/// The last «Probar», or the one under way.
#[derive(Debug, Clone, Default, Serialize)]
pub struct PageTest {
    pub running: bool,
    pub model: String,
    /// "1,2 s"
    pub took: String,
    pub text: String,
    pub error: String,
    pub reasoned: bool,
    /// What the model was told about thinking: "off", "minimal", "low"…
    pub thinking: &'static str,
}

/// "1,2 s": a time short enough that tenths matter, as it is written here.
pub fn seconds_es(ms: u64) -> String {
    format!("{:.1} s", ms as f64 / 1000.0).replace('.', ",")
}

/// "ok", "falta" or "sin_pedir" for each permission.
#[derive(Debug, Clone, Serialize)]
pub struct PagePermissions {
    pub mic: &'static str,
    pub accessibility: &'static str,
    pub input: &'static str,
}

/// A row of the dictation history, as the page draws it.
#[derive(Debug, Clone, Serialize)]
pub struct PageDictationRow {
    pub id: String,
    pub when: String,
    pub text: String,
    /// What whisper heard, only when the cleanup changed it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub raw: String,
    pub mode: String,
    pub app: String,
    pub duration: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// "1,2 s": how long that model took.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polish: Option<String>,
    pub pasted: bool,
}

impl From<&Dictation> for PageDictationRow {
    fn from(entry: &Dictation) -> Self {
        Self {
            id: entry.id.clone(),
            when: when_es(entry.at, Local::now().year()),
            text: entry.text.clone(),
            raw: if entry.raw.trim() == entry.text.trim() { String::new() } else { entry.raw.clone() },
            mode: entry.mode.clone(),
            app: entry.app.clone(),
            duration: duration_es(entry.duration_ms.div_ceil(1000)),
            model: entry.model.clone(),
            polish: entry.polish_ms.filter(|_| entry.model.is_some()).map(seconds_es),
            pasted: entry.pasted,
        }
    }
}

/// The dictation history for the page: the newest rows, as JSON. The rows
/// are in the order of `entries`, so a click's position finds its entry.
pub fn dictations_json(entries: &[Dictation]) -> String {
    let rows: Vec<PageDictationRow> = entries.iter().take(DICTATION_ROWS).map(PageDictationRow::from).collect();
    serde_json::to_string(&rows).unwrap_or_else(|_| "null".to_string())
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

/// "10 nov 17:05", with the year when it is not `this_year`: the lists go
/// back as far as the notes do.
fn when_es(at: DateTime<Local>, this_year: i32) -> String {
    let when = format!("{} {} {}", at.day(), month_short_es(at.date_naive()), at.format("%H:%M"));
    match at.year() == this_year {
        true => when,
        false => format!("{when} {}", at.year()),
    }
}

impl From<&HistoryEntry> for PageNote {
    fn from(entry: &HistoryEntry) -> Self {
        Self {
            when: when_es(entry.at, Local::now().year()),
            title: entry.title.clone(),
            minutes: entry.duration_min,
            snippet: String::new(),
            summary: String::new(),
            has_recording: false,
        }
    }
}

/// What only the disk knows about a note.
struct NoteFiles {
    summary: String,
    /// The screen video, which the note pipeline moves next to the note.
    video: Option<PathBuf>,
    /// The meeting's audio, while it is still in the recordings folder.
    audio: Option<PathBuf>,
}

impl NoteFiles {
    fn read(recordings: &Path, entry: &HistoryEntry) -> Self {
        let text = std::fs::read_to_string(&entry.note_path).unwrap_or_default();
        // The video's path is relative to the folder the notes hang from,
        // which is one of the note's ancestors.
        let video = video_of(&text).and_then(|rel| {
            entry.note_path.ancestors().skip(1).map(|dir| dir.join(&rel)).find(|p| p.is_file())
        });
        let audio = library::field(&text, "audio")
            .map(|name| recordings.join(name))
            .filter(|path| path.is_file())
            .or_else(|| stamped_recording(recordings, entry));
        Self { summary: summary_of(&text), video, audio }
    }
}

impl PageNote {
    /// The row with what only the disk knows: the summary written in the
    /// note and whether its recording is still around.
    fn with(entry: &HistoryEntry, files: &NoteFiles) -> Self {
        Self {
            snippet: snippet_of(&files.summary),
            summary: files.summary.clone(),
            has_recording: files.video.is_some() || files.audio.is_some(),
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

/// The recording of a meeting, if it is still on disk: its video, else its
/// audio in the recordings folder.
pub fn recording_for(recordings: &Path, entry: &HistoryEntry) -> Option<PathBuf> {
    let files = NoteFiles::read(recordings, entry);
    files.video.or(files.audio)
}

/// For a note that does not name its audio. Files in the recordings folder
/// are named after the second the capture started, which is a moment before
/// the meeting's own start time is taken.
fn stamped_recording(recordings: &Path, entry: &HistoryEntry) -> Option<PathBuf> {
    (0..=RECORDING_LEAD_SECS).find_map(|back| {
        let base = (entry.at - chrono::Duration::seconds(back))
            .format("%Y-%m-%d-%H%M%S")
            .to_string();
        [".mp4", "-mic.wav", ".wav"]
            .iter()
            .map(|suffix| recordings.join(format!("{base}{suffix}")))
            .find(|path| path.exists())
    })
}

fn video_of(note: &str) -> Option<String> {
    library::field(note, "video")
}

/// A row of the recordings list, as the page draws it.
#[derive(Debug, Clone, Serialize)]
pub struct PageRecording {
    pub when: String,
    /// "41 min"; empty while the recording is being written.
    pub duration: String,
    pub size: String,
    pub video: bool,
    /// Title of the note written from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What a click on a row of the recordings list needs.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingRow {
    pub file: PathBuf,
    pub note: Option<PathBuf>,
}

fn duration_es(secs: u64) -> String {
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 => format!("{} min", secs / 60),
        _ => format!("{} h {:02} min", secs / 3600, secs % 3600 / 60),
    }
}

fn size_es(bytes: u64) -> String {
    let (value, unit) = match bytes as f64 {
        b if b >= 1e9 => (b / 1e9, "GB"),
        b => (b / 1e6, "MB"),
    };
    format!("{} {unit}", format!("{value:.1}").replace('.', ","))
}

/// The two long lists of the window: every note and every recording. They
/// are read off the main thread and handed to the page whole when they
/// change, apart from the state that goes every second.
#[derive(Debug, Clone, Default)]
pub struct Library {
    /// In the order of the page's rows, so a click's position finds its note.
    pub notes: Vec<HistoryEntry>,
    pub recordings: Vec<RecordingRow>,
    /// `{notes, recordings}` as the page reads it.
    pub json: String,
}

impl Library {
    pub fn load(history_file: &Path, notes_root: &Path, recordings_dir: &Path) -> Self {
        let notes = library::notes(history_file, notes_root);
        let files: Vec<NoteFiles> =
            notes.iter().map(|entry| NoteFiles::read(recordings_dir, entry)).collect();
        let page_notes: Vec<PageNote> =
            notes.iter().zip(&files).map(|(entry, files)| PageNote::with(entry, files)).collect();
        let found = library::recordings(recordings_dir);
        let (recordings, page_recordings): (Vec<_>, Vec<_>) =
            found.iter().filter_map(|r| recording_row(r, &notes, &files)).unzip();
        #[derive(Serialize)]
        struct Page<'a> {
            notes: &'a [PageNote],
            recordings: &'a [PageRecording],
        }
        let json = serde_json::to_string(&Page { notes: &page_notes, recordings: &page_recordings })
            .unwrap_or_else(|_| "null".to_string());
        Self { notes, recordings, json }
    }
}

fn recording_row(
    recording: &Recording,
    notes: &[HistoryEntry],
    files: &[NoteFiles],
) -> Option<(RecordingRow, PageRecording)> {
    let note = files
        .iter()
        .position(|f| f.audio.as_ref().is_some_and(|audio| recording.files.contains(audio)));
    Some((
        RecordingRow {
            file: recording.files.first()?.clone(),
            note: note.map(|i| notes[i].note_path.clone()),
        },
        PageRecording {
            when: when_es(recording.at, Local::now().year()),
            duration: recording.secs.map(duration_es).unwrap_or_default(),
            size: size_es(recording.bytes),
            // The video leaves the folder once its note is written.
            video: recording.video || note.is_some_and(|i| files[i].video.is_some()),
            note: note.map(|i| notes[i].title.clone()),
        },
    ))
}

/// The page with the two fonts written into it, so it draws the same on a
/// machine that does not have them installed. A page given as a string has
/// nowhere to fetch them from.
fn with_fonts(page: &str) -> String {
    let face = |family: &str, weight: &str, font: &[u8]| {
        format!(
            "@font-face{{font-family:'{family}';font-weight:{weight};font-style:normal;\
             src:url(data:font/woff2;base64,{}) format('woff2')}}",
            base64(font)
        )
    };
    let faces = face("Inter Tight", "400 500", INTER_TIGHT) + &face("Geist Mono", "400", GEIST_MONO);
    page.replacen(FONTS_SLOT, &faces, 1)
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            out.push(match i <= chunk.len() {
                true => ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char,
                false => '=',
            });
        }
    }
    out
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

fn backdrop(theme: Theme) -> (u8, u8, u8) {
    match theme {
        Theme::Dark => GRAFITO,
        _ => CAL,
    }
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

/// Where a pill goes: centred near the bottom of the screen the pointer is on.
fn pill_position(target: &EventLoopWindowTarget<()>, margin: f64) -> Option<LogicalPosition<f64>> {
    let (at, screen) = pointer_screen(target)?;
    let (x, _) = centred(at, screen, PILL_SIZE);
    Some(LogicalPosition::new(x, at.1 + screen.1 - PILL_SIZE.1 - margin))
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
            .with_visible(false);
        builder = native::under_the_title_bar(builder);
        if let Some((at, screen)) = pointer_screen(target) {
            let (x, y) = centred(at, screen, size);
            builder = builder.with_position(LogicalPosition::new(x, y));
        }
        let window = builder.build(target)?;
        native::paint_backdrop(&window, backdrop(window.theme()));
        let webview = WebViewBuilder::new()
            .with_html(with_fonts(PAGE))
            // The web view would otherwise be white until the page draws,
            // which flashes when the system is in dark mode.
            .with_transparent(true)
            .with_ipc_handler(move |request: Request<String>| on_message(request.into_body()))
            .build(&window)?;
        Ok(Self { webview, window })
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    /// The system changed appearance. The page follows on its own; the
    /// window behind it does not.
    pub fn set_theme(&self, theme: Theme) {
        native::paint_backdrop(&self.window, backdrop(theme));
    }

    /// Puts the window on screen, in front and key, and the app with it.
    pub fn present(&self) {
        self.window.set_minimized(false);
        self.window.set_visible(true);
        // Also when the app does not get to be the active one: the window
        // still has to be seen.
        native::order_front(&self.window);
        native::activate_app();
        self.make_key();
    }

    /// Asks for key now: tao's `set_focus` only queues the request, so the
    /// window is not key yet when it returns.
    pub fn make_key(&self) {
        native::make_key(&self.window);
    }

    /// Key is only granted once the app is the active one, which macOS
    /// decides a moment after it is asked.
    pub fn is_key(&self) -> bool {
        self.window.is_focused()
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

    /// The lists of notes and recordings, when they change or the page asks.
    pub fn library(&self, library: &Library) {
        let script = format!(
            "(l => l && window.sttLibrary && window.sttLibrary(l))({});",
            if library.json.is_empty() { "null" } else { &library.json }
        );
        if let Err(e) = self.webview.evaluate_script(&script) {
            eprintln!("[stt-md] could not update the window's lists: {e}");
        }
    }

    /// Only the microphone level, between two full states, so the meter
    /// moves without redrawing the page.
    pub fn level(&self, level: f32) {
        push_level(&self.webview, level);
    }

    /// The dictation history, from [`dictations_json`].
    pub fn dictations(&self, json: &str) {
        let script = format!("(l => l && window.sttDictations && window.sttDictations(l))({json});");
        if let Err(e) = self.webview.evaluate_script(&script) {
            eprintln!("[stt-md] could not update the dictation history: {e}");
        }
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

/// The floating recorder of a dictation: a capsule with the voice as bars
/// and a timer, then what is being done with it, in a word.
///
/// The text is about to be pasted into the app in front, so this window
/// must never become the one with the keyboard. It is never made key, and
/// it lets every click through to whatever is under it: a click on a
/// window of an app is what brings that app to the front.
pub struct DictationPill {
    // Same order as `AppWindow`, for the same reason.
    webview: WebView,
    window: Window,
}

impl DictationPill {
    /// Made hidden, ahead of the first dictation: building a web view
    /// takes longer than the key takes to go down and up.
    pub fn open(
        target: &EventLoopWindowTarget<()>,
        on_message: impl Fn(String) + 'static,
    ) -> anyhow::Result<Self> {
        let mut builder = WindowBuilder::new()
            .with_title("stt-md")
            .with_inner_size(LogicalSize::new(DICTATION_PILL_SIZE.0, DICTATION_PILL_SIZE.1))
            .with_resizable(false)
            .with_decorations(false)
            // Only the capsule is drawn; the rest of the window is not there.
            .with_transparent(true)
            .with_always_on_top(true)
            .with_visible_on_all_workspaces(true)
            .with_focused(false)
            .with_visible(false);
        if let Some(at) = dictation_pill_position() {
            builder = builder.with_position(at);
        }
        let window = builder.build(target)?;
        // The page draws the capsule's shadow; the system's would be the
        // window's rectangle.
        native::no_shadow(&window);
        let _ = window.set_ignore_cursor_events(true);
        let webview = WebViewBuilder::new()
            .with_html(with_fonts(DICTATION_PAGE))
            .with_transparent(true)
            .with_ipc_handler(move |request: Request<String>| on_message(request.into_body()))
            .build(&window)?;
        Ok(Self { webview, window })
    }

    /// On screen, on the display that has the keyboard now, without
    /// activating: the app in front stays in front. Not tao's
    /// `set_visible`, which makes the window key.
    pub fn show(&self) {
        if let Some(at) = dictation_pill_position() {
            self.window.set_outer_position(at);
        }
        native::order_front(&self.window);
    }

    /// Off screen but alive, for the next dictation.
    pub fn hide(&self) {
        native::order_out(&self.window);
    }

    /// What the dictation is doing: `stage` is "escuchando" with its
    /// timer, "transcribiendo", "puliendo" (with what whisper heard, when
    /// it is to be shown) or "fuera" for the capsule to fade away.
    pub fn state(&self, stage: &str, timer: &str, raw: Option<&str>) {
        let state = dictation_pill_state(stage, timer, raw);
        let _ = self
            .webview
            .evaluate_script(&format!("window.sttDictation && window.sttDictation({state});"));
    }

    pub fn level(&self, level: f32) {
        push_level(&self.webview, level);
    }
}

/// How much of the transcript travels to the capsule, which shows two lines.
const PILL_RAW_CHARS: usize = 220;

/// The state of the dictation recorder as its page reads it.
fn dictation_pill_state(stage: &str, timer: &str, raw: Option<&str>) -> String {
    let raw = raw.map(str::trim).filter(|text| !text.is_empty()).map(|text| {
        let mut shown: String = text.chars().take(PILL_RAW_CHARS).collect();
        if text.chars().count() > PILL_RAW_CHARS {
            shown.push('…');
        }
        shown
    });
    serde_json::json!({ "stage": stage, "timer": timer, "raw": raw }).to_string()
}

/// "0:07", "1:05": a dictation is short, and the leading zero is noise.
pub fn dictation_timer(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// A screen as AppKit describes it: origin at the bottom left of the
/// primary screen, y growing upward, in points.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct ScreenRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

// SAFETY: the layout and encoding of `CGRect`, which is what `NSScreen`
// answers `frame` and `visibleFrame` with.
#[cfg(target_os = "macos")]
unsafe impl objc2::Encode for ScreenRect {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct(
        "CGRect",
        &[
            objc2::Encoding::Struct("CGPoint", &[objc2::Encoding::Double, objc2::Encoding::Double]),
            objc2::Encoding::Struct("CGSize", &[objc2::Encoding::Double, objc2::Encoding::Double]),
        ],
    );
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
struct EdgeInsets {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

// SAFETY: the layout and encoding of `NSEdgeInsets`.
#[cfg(target_os = "macos")]
unsafe impl objc2::Encode for EdgeInsets {
    const ENCODING: objc2::Encoding = objc2::Encoding::Struct("NSEdgeInsets", &[objc2::Encoding::Double, objc2::Encoding::Double, objc2::Encoding::Double, objc2::Encoding::Double]);
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// How far under the menu bar, or the notch, the capsule hangs.
const DICTATION_PILL_GAP: f64 = 6.0;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// How far below the top of its window the page draws the capsule.
const DICTATION_PILL_INSET: f64 = 8.0;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
/// The top left corner of the recorder's window, in tao's coordinates
/// (origin at the top left of the primary screen, y growing downward):
/// centred on `screen`, with the capsule just under whatever takes the
/// top of it. `safe_top` is the height of the notch's band, 0 on a screen
/// without one; `visible` is the screen without the menu bar and the Dock.
fn dictation_pill_origin(screen: ScreenRect, visible: ScreenRect, safe_top: f64, primary_height: f64) -> (f64, f64) {
    let menu_bar = (screen.y + screen.height) - (visible.y + visible.height);
    // On a notched screen the menu bar is as tall as the notch; the larger
    // of the two is where the free part of the screen starts.
    let taken = menu_bar.max(safe_top).max(0.0);
    let screen_top = primary_height - (screen.y + screen.height);
    let x = screen.x + (screen.width - DICTATION_PILL_SIZE.0) / 2.0;
    (x, screen_top + taken + DICTATION_PILL_GAP - DICTATION_PILL_INSET)
}

/// Where the dictation recorder goes: top centre of the screen that has
/// the keyboard, which is where the text is going, under its notch or
/// menu bar. `None` when AppKit has no screen to offer.
#[cfg(target_os = "macos")]
fn dictation_pill_position() -> Option<LogicalPosition<f64>> {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send, sel};
    // SAFETY: plain getters on `NSScreen`, on the main thread. `mainScreen`
    // is the screen of the window with the keyboard, `screens[0]` the one
    // the coordinates are measured from. `safeAreaInsets` is macOS 12; it
    // is asked for only where it exists.
    unsafe {
        let screen: *mut AnyObject = msg_send![class!(NSScreen), mainScreen];
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        let primary: *mut AnyObject = msg_send![screens, firstObject];
        if screen.is_null() || primary.is_null() {
            return None;
        }
        let frame: ScreenRect = msg_send![screen, frame];
        let visible: ScreenRect = msg_send![screen, visibleFrame];
        let primary_frame: ScreenRect = msg_send![primary, frame];
        let has_insets: bool = msg_send![screen, respondsToSelector: sel!(safeAreaInsets)];
        let safe_top = if has_insets {
            let insets: EdgeInsets = msg_send![screen, safeAreaInsets];
            insets.top
        } else {
            0.0
        };
        let (x, y) = dictation_pill_origin(frame, visible, safe_top, primary_frame.height);
        Some(LogicalPosition::new(x, y))
    }
}

/// Dictation never runs here, so its recorder is never placed.
#[cfg(not(target_os = "macos"))]
fn dictation_pill_position() -> Option<LogicalPosition<f64>> {
    None
}

/// The floating pill: timer, level and a stop button while a meeting is
/// being recorded and the app window is closed.
pub struct Pill {
    // Same order as `AppWindow`, for the same reason.
    webview: WebView,
    window: Window,
    /// How far from the bottom of the screen it sits.
    margin: f64,
}

impl Pill {
    pub fn open(
        target: &EventLoopWindowTarget<()>,
        on_message: impl Fn(String) + 'static,
    ) -> anyhow::Result<Self> {
        Self::build(target, PILL_MARGIN, on_message)
    }

    fn build(
        target: &EventLoopWindowTarget<()>,
        margin: f64,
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
        if let Some(at) = pill_position(target, margin) {
            builder = builder.with_position(at);
        }
        let window = builder.build(target)?;
        native::paint_backdrop(&window, backdrop(window.theme()));
        let webview = WebViewBuilder::new()
            .with_html(with_fonts(PILL_PAGE))
            .with_transparent(true)
            .with_ipc_handler(move |request: Request<String>| on_message(request.into_body()))
            .build(&window)?;
        let pill = Self { webview, window, margin };
        pill.order_front();
        Ok(pill)
    }

    /// Ordered front without activating: the app in front stays in front.
    /// Not tao's `set_visible`, which makes the window key.
    fn order_front(&self) {
        native::order_front(&self.window);
    }

    /// Back on screen, on the display the pointer is on now.
    pub fn show(&self, target: &EventLoopWindowTarget<()>) {
        if let Some(at) = pill_position(target, self.margin) {
            self.window.set_outer_position(at);
        }
        self.order_front();
    }

    /// Off screen but alive: building the web view again for every
    /// dictation would cost more than the dictation's own start.
    pub fn hide(&self) {
        native::order_out(&self.window);
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    /// The system changed appearance. The page follows on its own; the
    /// window behind it does not.
    pub fn set_theme(&self, theme: Theme) {
        native::paint_backdrop(&self.window, backdrop(theme));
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

/// What tao leaves out, asked of the system directly.
#[cfg(target_os = "macos")]
mod native {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send, sel};
    use tao::platform::macos::{WindowBuilderExtMacOS, WindowExtMacOS};
    use tao::window::{Window, WindowBuilder};

    /// The page draws under the title bar; the sidebar leaves room for the
    /// traffic lights.
    pub fn under_the_title_bar(builder: WindowBuilder) -> WindowBuilder {
        builder.with_titlebar_transparent(true).with_fullsize_content_view(true).with_title_hidden(true)
    }

    /// Brings the app to the front. `show` usually comes from another
    /// process (the CLI, or a second copy opened from Spotlight), and since
    /// macOS 14 an app in the background is only activated through
    /// `activate`. The older call stays for the systems before it and as a
    /// second ask: it costs nothing when the first one worked.
    pub fn activate_app() {
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let cooperative: bool = msg_send![app, respondsToSelector: sel!(activate)];
            if cooperative {
                let _: () = msg_send![app, activate];
            }
            let _: () = msg_send![app, activateIgnoringOtherApps: true];
        }
    }

    /// Paints the window behind its page. Straight to AppKit: tao 0.30
    /// passes the 0–255 components to `NSColor` unscaled, which comes out
    /// white.
    pub fn paint_backdrop(window: &Window, (r, g, b): (u8, u8, u8)) {
        let part = |c: u8| f64::from(c) / 255.0;
        unsafe {
            let color: *mut AnyObject = msg_send![
                class!(NSColor),
                colorWithSRGBRed: part(r),
                green: part(g),
                blue: part(b),
                alpha: 1.0f64
            ];
            let ns_window = window.ns_window() as *mut AnyObject;
            let _: () = msg_send![ns_window, setBackgroundColor: color];
        }
    }

    /// On screen without activating: the app in front stays in front. Not
    /// tao's `set_visible`, which makes the window key.
    pub fn order_front(window: &Window) {
        unsafe {
            let ns_window = window.ns_window() as *mut AnyObject;
            let _: () = msg_send![ns_window, orderFrontRegardless];
        }
    }

    pub fn order_out(window: &Window) {
        unsafe {
            let ns_window = window.ns_window() as *mut AnyObject;
            let _: () = msg_send![ns_window, orderOut: std::ptr::null::<AnyObject>()];
        }
    }

    pub fn make_key(window: &Window) {
        unsafe {
            let ns_window = window.ns_window() as *mut AnyObject;
            let _: () = msg_send![ns_window, makeKeyAndOrderFront: std::ptr::null::<AnyObject>()];
        }
    }

    pub fn no_shadow(window: &Window) {
        window.set_has_shadow(false);
    }
}

/// Elsewhere tao's own calls are enough: the window keeps the system's
/// title bar, and showing it is showing it.
#[cfg(not(target_os = "macos"))]
mod native {
    use tao::window::{Window, WindowBuilder};

    pub fn under_the_title_bar(builder: WindowBuilder) -> WindowBuilder {
        builder
    }

    pub fn activate_app() {}

    pub fn paint_backdrop(window: &Window, (r, g, b): (u8, u8, u8)) {
        window.set_background_color(Some((r, g, b, 255)));
    }

    pub fn order_front(window: &Window) {
        window.set_visible(true);
    }

    pub fn order_out(window: &Window) {
        window.set_visible(false);
    }

    pub fn make_key(window: &Window) {
        window.set_focus();
    }

    pub fn no_shadow(_window: &Window) {}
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
            summary: "Resumen: local (modelo)".to_string(),
            spend: "Gasto Gemini nov: US$0,00 · 0 resúmenes".to_string(),
            has_key: false,
            key_provider: "Gemini".to_string(),
            recordings: "1,2 GB".to_string(),
            level: 0.25,
            pill: false,
            keep_days: None,
            notes_dir: "/notas".to_string(),
            dictation: PageDictation {
                enabled: true,
                key: Some("⌘ derecho"),
                mode: "super".to_string(),
                modes: vec!["super".to_string(), "voz".to_string()],
                vocabulary: vec!["Zorzal".to_string()],
                replacements: 2,
                model: "modelo.bin".to_string(),
                model_missing: Some("otro.bin".to_string()),
                keep_audio_days: 7,
                raw_in_pill: true,
                llm: PageDictationLlm {
                    provider: "openrouter.ai".to_string(),
                    model: "maker/modelo".to_string(),
                    preset: Some("openrouter"),
                    own: true,
                    takes_key: true,
                    has_key: false,
                    slow: true,
                    presets: vec![PagePreset { word: "gemini", label: "Gemini Flash", model: "gemini-de-prueba".to_string() }],
                    models: stt_md::llm::models::parse_models(
                        r#"{"data":[{"id":"qwen/prueba","name":"Prueba","architecture":{"output_modalities":["text"]}}]}"#,
                    )
                    .unwrap(),
                    models_failed: false,
                    stats: vec![PageModelStat { model: "maker/modelo".to_string(), count: 3, median: "1,2 s".to_string() }],
                    test: Some(PageTest { model: "maker/modelo".to_string(), took: "0,9 s".to_string(), ..PageTest::default() }),
                },
            },
            permissions: PagePermissions { mic: "ok", accessibility: "falta", input: "sin_pedir" },
            platform: "macos",
            setup: PageSetup { downloading: Some("12 de 547 MB".to_string()), percent: Some(2), ..PageSetup::default() },
            opens_at_login: None,
        }
    }

    fn dictation(minute: u32, text: &str, raw: &str) -> Dictation {
        let at = Local.with_ymd_and_hms(2026, 11, 10, 17, minute, 0).unwrap();
        Dictation {
            id: stt_md::dictation::history::new_id(at),
            at,
            text: text.to_string(),
            raw: raw.to_string(),
            mode: "super".to_string(),
            app: "Notas".to_string(),
            bundle_id: None,
            duration_ms: 31_200,
            audio: None,
            model: Some("modelo-de-prueba".to_string()),
            polish_ms: Some(1234),
            pasted: true,
        }
    }

    #[test]
    fn the_dictation_history_has_the_shape_the_page_reads() {
        let entries = [dictation(9, "Hola, ¿cómo estás?", "eh hola cómo estás"), dictation(5, "Listo.", " Listo. ")];
        let json: serde_json::Value = serde_json::from_str(&dictations_json(&entries)).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                {
                    "id": "2026-11-10-170900-000", "when": when_es(entries[0].at, Local::now().year()),
                    "text": "Hola, ¿cómo estás?", "raw": "eh hola cómo estás", "mode": "super", "app": "Notas",
                    "duration": "32 s", "model": "modelo-de-prueba", "polish": "1,2 s", "pasted": true,
                },
                // The cleanup changed nothing: the raw text is not sent twice.
                {
                    "id": "2026-11-10-170500-000", "when": when_es(entries[1].at, Local::now().year()),
                    "text": "Listo.", "mode": "super", "app": "Notas",
                    "duration": "32 s", "model": "modelo-de-prueba", "polish": "1,2 s", "pasted": true,
                },
            ])
        );
        for key in ["id", "when", "text", "raw", "mode", "app", "duration", "model", "polish", "pasted"] {
            assert!(PAGE.contains(&format!("d.{key}")), "the page never reads «{key}» of a dictation");
        }
        for key in ["enabled", "key", "mode", "modes", "vocabulary", "replacements", "model", "model_missing", "keep_audio_days", "raw_in_pill", "llm"] {
            assert!(PAGE.contains(&format!("d.{key}")), "the page never reads «{key}» of the dictation settings");
        }
        let state = serde_json::to_value(sample_state()).unwrap();
        for key in state["dictation"]["llm"].as_object().unwrap().keys() {
            assert!(PAGE.contains(&format!("m.{key}")), "the page never reads «{key}» of the dictation model");
        }
        for key in state["dictation"]["llm"]["test"].as_object().unwrap().keys() {
            assert!(PAGE.contains(&format!("t.{key}")), "the page never reads «{key}» of the model test");
        }
        assert_eq!(seconds_es(1234), "1,2 s");
        assert_eq!(seconds_es(80), "0,1 s");
        assert_eq!(
            UiCommand::parse("dictation_llm:openrouter|maker/modelo"),
            Some(UiCommand::DictationLlm(Preset::OpenRouter, "maker/modelo".to_string()))
        );
        assert_eq!(UiCommand::parse("dictation_llm:openrouter|a b"), None);
        assert_eq!(UiCommand::parse("dictation_test"), Some(UiCommand::DictationTest));
        assert_eq!(UiCommand::parse("dictation_raw_pill:on"), Some(UiCommand::DictationRawPill(true)));
        assert_eq!(UiCommand::parse("dictation_raw_pill:off"), Some(UiCommand::DictationRawPill(false)));
        assert_eq!(UiCommand::parse("dictation_raw_pill:tal vez"), None);
        assert!(PAGE.contains("'dictation_raw_pill:'"));
        // Only the newest rows travel.
        let many: Vec<Dictation> = (0..DICTATION_ROWS + 5).map(|_| dictation(1, "a", "a")).collect();
        let json: serde_json::Value = serde_json::from_str(&dictations_json(&many)).unwrap();
        assert_eq!(json.as_array().unwrap().len(), DICTATION_ROWS);
    }

    #[test]
    fn dictation_clicks_parse_and_are_not_menu_actions() {
        assert_eq!(UiCommand::parse("dictation_copy:3"), Some(UiCommand::DictationCopy(3)));
        assert_eq!(UiCommand::parse("dictation_paste:0"), Some(UiCommand::DictationPaste(0)));
        assert_eq!(UiCommand::parse("dictation_paste:x"), None);
        assert_eq!(UiCommand::parse("dictation_mode:voz"), Some(UiCommand::DictationMode("voz".to_string())));
        assert_eq!(UiCommand::parse("dictation_mode:"), None);
        assert_eq!(UiCommand::parse("permission:mic"), Some(UiCommand::Permission(Permission::Microphone)));
        assert_eq!(
            UiCommand::parse("permission:accessibility"),
            Some(UiCommand::Permission(Permission::Accessibility))
        );
        assert_eq!(UiCommand::parse("permission:input"), Some(UiCommand::Permission(Permission::InputMonitoring)));
        assert_eq!(UiCommand::parse("permission:root"), None);
        for command in [
            UiCommand::DictationCopy(0),
            UiCommand::DictationPaste(0),
            UiCommand::DictationMode("voz".to_string()),
            UiCommand::Permission(Permission::Microphone),
        ] {
            assert!(command.action(&[], &[], &[]).is_none());
        }
        for sent in ["'dictation_copy:'", "'dictation_paste:'", "'dictation_mode:'"] {
            assert!(PAGE.contains(sent), "the page never sends {sent}");
        }
        for which in ["mic", "accessibility", "input"] {
            assert!(PAGE.contains(&format!("data-send=\"permission:{which}\"")));
            assert!(PAGE.contains(&format!("id=\"perm-{which}\"")));
        }
        // ⌘1 to ⌘6, in the order of the sidebar.
        assert!(PAGE.contains("const TABS = ['inicio', 'notas', 'grabaciones', 'resumen', 'config', 'dictado'];"));
    }

    #[test]
    fn the_state_has_the_shape_the_page_reads() {
        let json: serde_json::Value = serde_json::from_str(&sample_state().to_json()).unwrap();
        let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
        let mut expected = vec![
            "version", "recording", "timer", "source", "hotkey", "mode", "video_supported", "processing",
            "failed", "summary", "spend", "has_key", "key_provider", "recordings", "level", "pill", "keep_days",
            "notes_dir", "dictation", "permissions", "platform", "setup", "opens_at_login",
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
        let row = note("Seguimiento semanal");
        assert_eq!(when_es(row.at, 2026), "10 nov 17:05");
        assert_eq!(when_es(row.at, 2027), "10 nov 17:05 2026");
        assert_eq!(
            serde_json::to_value(PageNote::from(&row)).unwrap(),
            serde_json::json!({
                "title": "Seguimiento semanal",
                "when": when_es(row.at, Local::now().year()),
                "minutes": 32,
            })
        );
    }

    #[test]
    fn positions_map_to_the_rows_the_page_was_given() {
        let recent = [note("primera"), note("segunda")];
        let failed = [failed_job(1), failed_job(2)];

        match UiCommand::OpenNote(1).action(&recent, &failed, &[]) {
            Some(Action::OpenNote(path)) => assert_eq!(path, recent[1].note_path),
            other => panic!("unexpected {other:?}"),
        }
        match UiCommand::Retry(0).action(&recent, &failed, &[]) {
            Some(Action::Retry(job)) => assert_eq!(job, failed[0]),
            other => panic!("unexpected {other:?}"),
        }
        // A row that went away between the push and the click.
        assert!(UiCommand::OpenNote(2).action(&recent, &failed, &[]).is_none());
        assert!(UiCommand::Retry(2).action(&recent, &failed, &[]).is_none());
        assert!(UiCommand::OpenNote(0).action(&[], &[], &[]).is_none());
        assert!(UiCommand::Retry(0).action(&[], &[], &[]).is_none());
    }

    #[test]
    fn every_other_click_is_a_menu_action() {
        let (recent, failed) = ([note("a")], [failed_job(1)]);
        assert!(matches!(UiCommand::Toggle.action(&recent, &failed, &[]), Some(Action::Toggle)));
        assert!(matches!(
            UiCommand::SetCaptureMode(CaptureMode::AudioVideo).action(&recent, &failed, &[]),
            Some(Action::SetCaptureMode(CaptureMode::AudioVideo))
        ));
        assert!(matches!(UiCommand::Quit.action(&recent, &failed, &[]), Some(Action::Quit)));
        // These two are about the window, not the app.
        assert!(UiCommand::Ready.action(&recent, &failed, &[]).is_none());
        assert!(UiCommand::Close.action(&recent, &failed, &[]).is_none());
        assert!(UiCommand::Drag.action(&recent, &failed, &[]).is_none());
        assert!(matches!(UiCommand::Show.action(&recent, &failed, &[]), Some(Action::ShowWindow)));
    }

    #[test]
    fn a_note_row_reveals_its_file() {
        let recent = [note("primera"), note("segunda")];
        match UiCommand::NoteFolder(1).action(&recent, &[], &[]) {
            Some(Action::Reveal(path)) => assert_eq!(path, recent[1].note_path),
            other => panic!("unexpected {other:?}"),
        }
        assert!(UiCommand::NoteFolder(2).action(&recent, &[], &[]).is_none());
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

        let bare = PageNote::with(&entry, &NoteFiles::read(&dir, &entry));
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

        let json = serde_json::to_value(PageNote::with(&entry, &NoteFiles::read(&dir, &entry))).unwrap();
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
    fn the_lists_cover_every_note_and_recording() {
        let root = std::env::temp_dir().join(format!("stt-md-lists-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (notes, recordings) = (root.join("notas"), root.join("grabaciones"));
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::create_dir_all(&recordings).unwrap();
        let front = |day: u32, audio: &str| {
            format!(
                "---\ndate: 2025-02-{day:02}\ntime: 10:00\ntitle: \"Reunión {day}\"\nduration_min: 20\n\
                 audio: {audio}\nsource: stt-md\n---\n\n## Resumen\n\nPunto {day}.\n"
            )
        };
        // More notes than the menu ever shows, none of them in the history.
        for day in 1..=12 {
            std::fs::write(notes.join(format!("{day}.md")), front(day, &format!("2025-02-{day:02}-095958-mic.wav"))).unwrap();
        }
        std::fs::write(recordings.join("2025-02-12-095958-mic.wav"), b"").unwrap();
        std::fs::write(recordings.join("2025-02-12-095958-sys.wav"), b"").unwrap();
        std::fs::write(recordings.join("2025-03-01-080000.mp4"), vec![0u8; 2_500_000]).unwrap();

        let library = Library::load(&root.join("history.jsonl"), &notes, &recordings);
        assert_eq!(library.notes.len(), 12);
        assert_eq!(library.notes[0].title, "Reunión 12");
        assert_eq!(library.notes[11].title, "Reunión 1");
        assert_eq!(
            library.recordings,
            vec![
                RecordingRow { file: recordings.join("2025-03-01-080000.mp4"), note: None },
                RecordingRow {
                    file: recordings.join("2025-02-12-095958-mic.wav"),
                    note: Some(notes.join("12.md")),
                },
            ]
        );

        let when = |month, day, hour, minute| {
            when_es(Local.with_ymd_and_hms(2025, month, day, hour, minute, 0).unwrap(), Local::now().year())
        };
        let json: serde_json::Value = serde_json::from_str(&library.json).unwrap();
        assert_eq!(json["notes"].as_array().unwrap().len(), 12);
        assert_eq!(json["notes"][0]["snippet"], "Punto 12.");
        assert_eq!(json["notes"][0]["has_recording"], true);
        assert!(json["notes"][1].get("has_recording").is_none());
        assert_eq!(
            json["recordings"],
            serde_json::json!([
                { "when": when(3, 1, 8, 0), "duration": "", "size": "2,5 MB", "video": true },
                { "when": when(2, 12, 9, 59), "duration": "", "size": "0,0 MB", "video": false, "note": "Reunión 12" },
            ])
        );
        for key in ["when", "duration", "size", "video", "note"] {
            assert!(PAGE.contains(&format!("r.{key}")), "the page never reads «{key}» of a recording");
        }

        match UiCommand::Recording(1).action(&[], &[], &library.recordings) {
            Some(Action::Reveal(path)) => assert_eq!(path, recordings.join("2025-02-12-095958-mic.wav")),
            other => panic!("unexpected {other:?}"),
        }
        match UiCommand::RecordingNote(1).action(&[], &[], &library.recordings) {
            Some(Action::OpenNote(path)) => assert_eq!(path, notes.join("12.md")),
            other => panic!("unexpected {other:?}"),
        }
        // A recording without a note, and a row that is gone.
        assert!(UiCommand::RecordingNote(0).action(&[], &[], &library.recordings).is_none());
        assert!(UiCommand::Recording(2).action(&[], &[], &library.recordings).is_none());
        assert_eq!(UiCommand::parse("recording:4"), Some(UiCommand::Recording(4)));
        assert_eq!(UiCommand::parse("recording_note:0"), Some(UiCommand::RecordingNote(0)));
        assert_eq!(UiCommand::parse("recording"), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn durations_and_sizes_read_as_the_menu_writes_them() {
        assert_eq!(duration_es(45), "45 s");
        assert_eq!(duration_es(60 * 41 + 30), "41 min");
        assert_eq!(duration_es(3600 + 5 * 60), "1 h 05 min");
        assert_eq!(size_es(12_340_000), "12,3 MB");
        assert_eq!(size_es(1_250_000_000), "1,2 GB");
    }

    /// The roles a page defines, light or dark, with `var(--x)` followed down
    /// to the colour of the palette.
    fn tokens(page: &str, dark: bool) -> std::collections::HashMap<String, (u8, u8, u8)> {
        // A Windows checkout may hand the page over with CRLF line endings.
        let page = page.replace("\r\n", "\n");
        let (light, rest) = page.split_once("@media (prefers-color-scheme:dark)").unwrap();
        let rest = &rest[..rest.find("}\n}").or_else(|| rest.find("}\n")).unwrap()];
        let mut raw = std::collections::HashMap::new();
        let blocks = if dark { vec![light, rest] } else { vec![light] };
        for block in blocks {
            for declaration in block.split(['{', ';', '}', '\n']) {
                if let Some((name, value)) = declaration.trim().split_once(':') {
                    if let Some(name) = name.trim().strip_prefix("--") {
                        raw.insert(name.to_string(), value.trim().to_string());
                    }
                }
            }
        }
        let resolve = |value: &String| {
            let mut value = value;
            loop {
                if let Some(name) = value.strip_prefix("var(--").and_then(|v| v.strip_suffix(')')) {
                    value = raw.get(name)?;
                    continue;
                }
                let hex = value.strip_prefix('#').filter(|h| h.len() == 6)?;
                let part = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
                return Some((part(0)?, part(2)?, part(4)?));
            }
        };
        raw.iter().filter_map(|(name, value)| Some((name.clone(), resolve(value)?))).collect()
    }

    /// WCAG 2 contrast ratio.
    fn contrast(a: (u8, u8, u8), b: (u8, u8, u8)) -> f64 {
        let luminance = |(r, g, b): (u8, u8, u8)| {
            let linear = |c: u8| {
                let c = f64::from(c) / 255.0;
                if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn the_dark_theme_is_the_palette_turned_over_and_readable() {
        assert!((contrast((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
        let dark = tokens(PAGE, true);
        for text in ["texto", "texto2", "texto3"] {
            for surface in ["fondo", "lateral", "realce"] {
                let ratio = contrast(dark[text], dark[surface]);
                assert!(ratio >= 4.5, "--{text} on --{surface} is {ratio:.2}:1");
            }
        }
        // The primary button: the page colour written on the text colour.
        assert_eq!((dark["texto"], dark["fondo"]), (CAL, GRAFITO));
        // Not text: the dot and the separators only have to be told apart.
        assert_eq!(dark["punto"], (0x7C, 0x8A, 0x8F));
        assert!(contrast(dark["punto"], dark["fondo"]) >= 3.0);
        for surface in ["fondo", "lateral", "realce"] {
            assert!(contrast(dark["linea"], dark[surface]) > 1.1);
        }

        // What the native windows are painted with is what the pages draw.
        for page in [PAGE, PILL_PAGE, DICTATION_PAGE] {
            assert_eq!(tokens(page, false)["fondo"], backdrop(Theme::Light));
            assert_eq!(tokens(page, true)["fondo"], backdrop(Theme::Dark));
            assert_eq!(tokens(page, true)["texto"], CAL);
            assert!(page.contains("color-scheme:light dark"));
        }
        // Nothing in the rules is tied to one appearance.
        let rules = PAGE.split_once("*{box-sizing").unwrap().1.split_once("</style>").unwrap().0;
        for fixed in ["cal", "bruma", "piedra", "liquen", "niebla", "ceniza", "grafito"] {
            assert!(!rules.contains(&format!("var(--{fixed})")), "a rule uses --{fixed} directly");
        }
    }

    #[test]
    fn the_dictation_recorder_is_told_its_stage_and_what_was_heard() {
        let state = |stage, raw| -> serde_json::Value {
            serde_json::from_str(&dictation_pill_state(stage, "0:07", raw)).unwrap()
        };
        assert_eq!(
            state("escuchando", None),
            serde_json::json!({ "stage": "escuchando", "timer": "0:07", "raw": null })
        );
        assert_eq!(state("puliendo", Some(" hola, ¿cómo estás? "))["raw"], "hola, ¿cómo estás?");
        assert_eq!(state("puliendo", Some("  "))["raw"], serde_json::Value::Null);
        // Only what fits in two lines travels, cut on a character.
        let long = "ñ".repeat(PILL_RAW_CHARS + 50);
        let shown = state("puliendo", Some(&long))["raw"].as_str().unwrap().to_string();
        assert_eq!(shown.chars().count(), PILL_RAW_CHARS + 1);
        assert!(shown.ends_with('…'));
        // Quotes and line breaks arrive as text, not as script.
        let odd = dictation_pill_state("puliendo", "0:01", Some("dijo \"hola\"\n</script>"));
        assert!(serde_json::from_str::<serde_json::Value>(&odd).is_ok());
        assert_eq!(dictation_timer(7), "0:07");
        assert_eq!(dictation_timer(65), "1:05");
        // The page reads what is sent, and answers with a word the app knows.
        for key in ["stage", "timer", "raw"] {
            assert!(DICTATION_PAGE.contains(&format!("d.{key}")), "the recorder never reads «{key}»");
        }
        for stage in ["escuchando", "puliendo", "fuera"] {
            assert!(DICTATION_PAGE.contains(&format!("'{stage}'")), "the recorder does not know «{stage}»");
        }
        assert!(DICTATION_PAGE.contains("'meter:'"));
        // A clear window: the page must not paint behind the capsule.
        assert!(DICTATION_PAGE.contains("html,body{height:100%;overflow:hidden;background:transparent"));
        // And the capsule has fully rounded ends whatever its height.
        assert!(DICTATION_PAGE.contains("border-radius:999px"));
    }

    #[test]
    fn the_recorder_hangs_under_the_notch_or_the_menu_bar() {
        let rect = |x, y, width, height| ScreenRect { x, y, width, height };
        let (w, _) = DICTATION_PILL_SIZE;
        let under = DICTATION_PILL_GAP - DICTATION_PILL_INSET;
        // A notched laptop screen: the notch's band is 38 points, and so
        // is its menu bar.
        let laptop = rect(0.0, 0.0, 1512.0, 982.0);
        let (x, y) = dictation_pill_origin(laptop, rect(0.0, 70.0, 1512.0, 874.0), 38.0, 982.0);
        assert_eq!((x, y), ((1512.0 - w) / 2.0, 38.0 + under));
        // No notch: under a 25 point menu bar.
        let plain = rect(0.0, 0.0, 1440.0, 900.0);
        let (_, y) = dictation_pill_origin(plain, rect(0.0, 0.0, 1440.0, 875.0), 0.0, 900.0);
        assert_eq!(y, 25.0 + under);
        // A second screen to the right, taller, its bottom below the
        // primary's: centred on itself, measured from the primary's top.
        let side = rect(1512.0, -98.0, 1920.0, 1080.0);
        let (x, y) = dictation_pill_origin(side, rect(1512.0, -98.0, 1920.0, 1055.0), 0.0, 982.0);
        assert_eq!(x, 1512.0 + (1920.0 - w) / 2.0);
        assert_eq!(y, 982.0 - (-98.0 + 1080.0) + 25.0 + under);
        // A menu bar that hides itself leaves nothing taken: the top edge.
        let (_, y) = dictation_pill_origin(plain, plain, 0.0, 900.0);
        assert_eq!(y, under);
        // The page draws the capsule where the window expects it, and small.
        assert!(DICTATION_PAGE.contains(&format!("padding-top:{DICTATION_PILL_INSET}px")));
        assert!(DICTATION_PAGE.contains("width:172px;height:34px"));
    }

    #[test]
    fn the_pages_carry_their_fonts() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xFB, 0xFF, 0xFE]), "+//+");
        for page in [PAGE, PILL_PAGE, DICTATION_PAGE] {
            assert_eq!(page.matches(FONTS_SLOT).count(), 1);
            let page = with_fonts(page);
            assert!(!page.contains(FONTS_SLOT));
            assert!(page.contains("font-family:'Inter Tight';font-weight:400 500"));
            assert!(page.contains("font-family:'Geist Mono';font-weight:400"));
        }
        // WOFF2, not the full TTF: the page is parsed every time a window opens.
        for font in [INTER_TIGHT, GEIST_MONO] {
            assert_eq!(&font[..4], b"wOF2");
            assert!(font.len() < 100_000);
        }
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
        assert_eq!(UiCommand::parse("download_model"), Some(UiCommand::DownloadModel));
        assert_eq!(UiCommand::parse("login:on"), Some(UiCommand::OpensAtLogin(true)));
        assert_eq!(UiCommand::parse("login:off"), Some(UiCommand::OpensAtLogin(false)));
        assert_eq!(UiCommand::parse("login:maybe"), None);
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
            "quit", "drag", "dictation_key", "dictation_remove_key", "dictation_test", "download_model",
            "note:", "note_folder:", "note_recording:", "recording:", "recording_note:", "retry:",
        ] {
            // Sent from a script, or named by the button that sends it.
            // An indexed message is put together from its name and the row.
            let sent = PAGE.contains(&format!("'{word}'"))
                || PAGE.contains(&format!("'{}'", word.trim_end_matches(':')))
                || PAGE.contains(&format!("data-send=\"{word}\""));
            assert!(sent, "the page never sends «{word}»");
            let message = if word.ends_with(':') { format!("{word}0") } else { word.to_string() };
            assert!(UiCommand::parse(&message).is_some(), "«{word}» does not parse");
        }
    }
}
