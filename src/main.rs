// No console window behind the app when it is opened from the Start menu;
// a command line run borrows the terminal's (see `main`).
#![cfg_attr(windows, windows_subsystem = "windows")]

use stt_md::dictation::controller::{Controller as Dictation, Event as DictationEvent, Outcome, Stage as DictationStage};
use stt_md::dictation::hotkey::{Command as DictationKey, TriggerKey};
use stt_md::dictation::os::{self as dictation_os, Hotkey};
use stt_md::{
    activity::KeepAwake, api_key, app_state, calendar_reminder, config, control, dictation, history, jobs,
    logging, meeting_detector, model_download, notifications, paths, pipeline, recording, sounds, usage,
    vault,
};

mod app {
    pub mod icon;
    pub mod menu;
    pub mod window;
}

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use chrono::{DateTime, Local};
use crossbeam_channel::{unbounded, Receiver, Sender};
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use parking_lot::{Mutex, RwLock};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
#[cfg(target_os = "macos")]
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS, EventLoopWindowTargetExtMacOS};
use tao::window::{Theme, WindowId};
use tray_icon::menu::{MenuEvent, MenuId};
use tray_icon::TrayIcon;

use app::icon;
use app::menu::{pretty_hotkey, Action, AppMenu, RECENT_NOTES};
use app::window::{
    dictation_timer, dictations_json, seconds_es, AppWindow, DictationPill, DICTATION_PILL_LEAVE, Library, PageDictation, PageDictationLlm, PageFailed, PageModelStat,
    PagePermissions, PagePreset, PageSetup, PageState, PageTest, Pill, UiCommand,
};
use app_state::AppState;
use config::{Config, OutputMode};
use jobs::{Job, JobEvent, JobStatus, SharedConfig};
use stt_md::llm::models::{self, Model, Preset, Reasons};
use stt_md::llm::Backend;
use pipeline::{RecordingInput, Stage};
use recording::{CaptureMode, RecordingSession};

/// Hard cap on a single recording; beyond this the Stop was forgotten.
const MAX_RECORDING_HOURS: i64 = 4;
/// Quiet time after which a still-running recording is probably a forgotten
/// Stop (meeting over, laptop left open).
const SILENCE_REMINDER: Duration = Duration::from_secs(5 * 60);
/// How often the menubar title, tooltip and status line are redrawn.
const REDRAW: Duration = Duration::from_millis(900);
/// How long the event loop sleeps when nothing wakes it. Clicks, the shortcut,
/// control commands and job progress all wake it themselves, so the timer is
/// only there for the clock in the menubar and the periodic checks.
const TICK_BUSY: Duration = Duration::from_millis(500);
const TICK_IDLE: Duration = Duration::from_secs(2);
/// While a level meter is on screen.
const TICK_METER: Duration = Duration::from_millis(100);
/// How long a new window is given to become key before its frame is logged.
const KEY_WAIT: Duration = Duration::from_secs(2);
const CONFIG_CHECK: Duration = Duration::from_secs(2);
const SPEND_REFRESH: Duration = Duration::from_secs(60);
/// How often the vault is swept for what the iPhone app needs: the tag index
/// it reads and the daily links for the meetings it uploads.
const VAULT_SYNC: Duration = Duration::from_secs(10 * 60);
/// How long a dictation waits before it shows its pill and plays its sound.
/// The key that starts it is also half of every ⌘ shortcut typed with that
/// hand, and those are over, and cancelled, well inside this.
const TICK_DICTATION: Duration = Duration::from_millis(16);
/// The least time between two levels sent to the floating recorder: one
/// per frame of a 60 Hz screen.
const LEVEL_EVERY: Duration = Duration::from_millis(16);

const USAGE: &str = "\
stt-md                 abre la app en la menubar
stt-md toggle          empieza o detiene la grabación en la app abierta
stt-md start | stop    lo mismo, sin alternar
stt-md status          estado de la app abierta, en JSON
stt-md quit            cierra la app abierta; lo que esté grabando queda en cola
stt-md show            abre la ventana de la app abierta, o la trae al frente
stt-md start --video   empieza grabando audio + pantalla (--audio: solo audio)
stt-md sync-vault       publica los tags del vault para el iPhone y enlaza sus reuniones en el daily
stt-md import-superwhisper <settings.json>
                       trae el vocabulario y los reemplazos de Superwhisper a config.toml
stt-md --selftest [s] [--video]
                       graba s segundos (20) y procesa, sin menubar";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(windows)]
    if !args.is_empty() {
        stt_md::windows::attach_parent_console();
    }
    match args.first().map(String::as_str) {
        Some("--selftest") => {
            // On Windows the run also lands in a file, which is what someone
            // who is not at the terminal can send back.
            #[cfg(windows)]
            if logging::redirect_to_file(&paths::selftest_log()) {
                println!(
                    "\n=== stt-md {} --selftest {} ===",
                    env!("CARGO_PKG_VERSION"),
                    Local::now().format("%Y-%m-%d %H:%M:%S")
                );
            }
            let seconds = args
                .iter()
                .skip(1)
                .find_map(|s| s.parse().ok())
                .unwrap_or(20);
            let mode = if args.iter().any(|a| a == "--video") {
                CaptureMode::AudioVideo
            } else {
                CaptureMode::Audio
            };
            match selftest(seconds, mode) {
                Ok(()) => {
                    println!("[selftest] ✓ todo el camino funciona");
                    #[cfg(windows)]
                    println!("[selftest] registro: {}", paths::selftest_log().display());
                    logging::drain();
                }
                Err(e) => {
                    eprintln!("[selftest] ✗ falló: {e:#}");
                    #[cfg(windows)]
                    eprintln!("[selftest] registro: {}", paths::selftest_log().display());
                    logging::drain();
                    std::process::exit(1);
                }
            }
        }
        Some("help" | "--help" | "-h") => println!("{USAGE}"),
        Some("sync-vault") if args.len() == 1 => {
            if let Err(e) = sync_vault_once() {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
        Some("import-superwhisper") => match args.get(1).map(Path::new) {
            Some(path) if args.len() == 2 => {
                if let Err(e) = import_superwhisper(path) {
                    eprintln!("{e:#}");
                    std::process::exit(1);
                }
            }
            _ => {
                eprintln!("uso: stt-md import-superwhisper <ruta a settings.json>");
                std::process::exit(2);
            }
        },
        Some(_) => match control::Command::parse(&args.join(" ")) {
            Some(command) => match control::send(&paths::socket_path(), command) {
                Ok(reply) => {
                    println!("{reply}");
                    if reply.starts_with("error") {
                        std::process::exit(1);
                    }
                }
                Err(e) => {
                    eprintln!("{e:#}");
                    std::process::exit(1);
                }
            },
            None => {
                eprintln!("comando desconocido: {}\n\n{USAGE}", args.join(" "));
                std::process::exit(2);
            }
        },
        None => {
            if logging::redirect_to_file(&paths::log_file()) {
                println!(
                    "\n=== stt-md {} arrancó {} ===",
                    env!("CARGO_PKG_VERSION"),
                    Local::now().format("%Y-%m-%d %H:%M:%S")
                );
            }
            if let Err(e) = run() {
                let msg = format!("{e:#}");
                eprintln!("[stt-md] fatal: {msg}");
                logging::drain();
                // Launched as .app there is no terminal: surface the error
                // visually or the app just silently never appears.
                show_fatal_alert(&msg);
                std::process::exit(1);
            }
        }
    }
}

/// Record, stop and process without touching the menubar.
///
/// The permissions this app needs are bound to the signature of the bundle, so
/// every rebuild asks for them again — and the only way to know they took hold
/// used to be starting a real meeting by hand and hoping. Running the same
/// binary from the same bundle exercises the whole path under the identity that
/// actually holds the grants.
fn selftest(seconds: u64, mode: CaptureMode) -> anyhow::Result<()> {
    let cfg = Config::load_or_init()?;
    println!(
        "[selftest] stt-md {} en {} {}; datos en {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        paths::app_support_dir().display()
    );
    if let Some(name) = cfg.missing_model() {
        println!("[selftest] falta el modelo {name}; descargándolo");
        let mut shown = None;
        model_download::download(name, &cfg.whisper_model_path(), |p| {
            let step = p.percent().map(|pct| pct / 10);
            if step != shown {
                shown = step;
                println!("[selftest] modelo: {}", p.text());
            }
        })?;
    }
    cfg.validate()?;

    let (mut session, used_system) = RecordingSession::start_with_fallback()?;
    let why_not = if cfg!(target_os = "macos") {
        "NO (falta el permiso de Grabación de pantalla)"
    } else {
        "NO (no se pudo abrir la salida de audio; mira el registro)"
    };
    println!(
        "[selftest] grabando {seconds}s — audio del sistema: {}",
        if used_system { "sí" } else { why_not }
    );
    if mode.records_video() {
        let path = session.start_video()?;
        println!("[selftest] video de pantalla: {}", path.display());
    }
    let session_offset = session.video_offset_ms();
    let started_at = Local::now();
    thread::sleep(Duration::from_secs(seconds));

    let output = session.stop()?;
    println!("[selftest] detenido sin colgarse: {}", output.mic_path.display());
    if let Some(sys) = &output.sys_path {
        println!("[selftest] pista del sistema: {}", sys.display());
    }
    if let Some(video) = &output.video_path {
        let bytes = std::fs::metadata(video).map(|m| m.len()).unwrap_or(0);
        println!(
            "[selftest] video: {} ({:.1} MB)",
            video.display(),
            bytes as f64 / 1_000_000.0
        );
    } else if mode.records_video() {
        anyhow::bail!("se pidió video y la grabación no dejó archivo");
    }

    let input = RecordingInput {
        mic_path: output.mic_path,
        sys_path: output.sys_path,
        video_path: output.video_path,
        video_offset_ms: session_offset,
        started_at,
        duration_min: Some(1),
        calendar_title: None,
    };
    let meeting = pipeline::process(&input, &cfg, &mut |stage| {
        println!("[selftest] {}", stage.label());
    })?;
    println!("[selftest] nota escrita: {}", meeting.note_path.display());
    Ok(())
}

/// One pass of the vault sync the app runs every [`VAULT_SYNC`].
fn sync_vault_once() -> anyhow::Result<()> {
    let cfg = Config::load_or_init()?;
    anyhow::ensure!(
        cfg.output_mode == OutputMode::Obsidian,
        "sync-vault necesita output_mode = \"obsidian\" en {}",
        Config::config_path().display()
    );
    cfg.validate_output()?;
    let report = vault::phone::sync_vault(&cfg)?;
    println!("vault:  {}", cfg.vault_root.display());
    println!(
        "índice: {} tags en {} ({})",
        report.tags,
        vault::phone::VOCABULARY_INDEX,
        if report.index_written { "escrito" } else { "sin cambios" }
    );
    println!("enlazadas en su daily: {}", report.linked.len());
    for meeting in &report.linked {
        println!("  {} — {}", meeting.started_at.format("%Y-%m-%d %H:%M"), meeting.stem);
    }
    Ok(())
}

/// Merges Superwhisper's vocabulary and replacements into `config.toml`.
/// The running app picks the file up on its own, as with any other edit.
fn import_superwhisper(settings_path: &Path) -> anyhow::Result<()> {
    use anyhow::Context;
    let json = std::fs::read_to_string(settings_path)
        .with_context(|| format!("no se pudo leer {}", settings_path.display()))?;
    let settings = dictation::import::parse(&json)?;
    // Creates the file with the defaults when this is the first run.
    Config::load_or_init()?;
    let config_path = Config::config_path();
    let before = std::fs::read_to_string(&config_path)?;
    let (after, merged) = dictation::import::merge(&before, &settings)?;
    // Never leave behind a file the app cannot read.
    toml::from_str::<Config>(&after).context("el resultado no sería una configuración válida; no se cambió nada")?;
    if after != before {
        std::fs::write(&config_path, after)?;
    }
    println!(
        "Vocabulario: {} términos nuevos ({} ya estaban). Reemplazos: {} nuevos ({} ya estaban).\n{}",
        merged.vocabulary_added,
        merged.vocabulary_known,
        merged.replacements_added,
        merged.replacements_known,
        config_path.display()
    );
    Ok(())
}

/// Two copies of the app (the installed one and the build in `dist/`) both
/// show up in Spotlight under the same name, and opening both put two icons in
/// the menubar that each recorded on their own. The first instance holds an
/// exclusive lock on a file next to the config; a second one finds it taken
/// and quits before drawing anything. The OS drops the lock if the app dies.
fn claim_single_instance() -> anyhow::Result<Option<std::fs::File>> {
    let path = Config::config_path().with_file_name("stt-md.lock");
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// The model whose provider the key buttons are about: the first of the
/// chain that takes a key. `None` when everything runs on this machine.
fn key_backend(cfg: &Config) -> Option<Backend> {
    // Without `[llm]` the chain only has Gemini once a key is saved, and
    // the buttons are how one gets saved.
    let gemini = Backend::Gemini { model: stt_md::llm::gemini::DEFAULT_MODEL.to_string() };
    let fallback = cfg.llm.is_none().then_some(gemini);
    cfg.summary_chain().into_iter().find(|b| b.key_name().is_some()).or(fallback)
}

/// Asks for the key of the chosen provider, proves it works and saves it.
fn configure_key(backend: &Backend) {
    let (Some(name), label) = (backend.key_name(), backend.provider_label()) else {
        return;
    };
    let Some(key) = api_key::ask_for_key(&label) else {
        return;
    };
    let proven = match backend {
        Backend::Gemini { .. } => api_key::validate_gemini_key(&key),
        // One tiny question: proves the key, the URL and the model at once.
        Backend::OpenAi { base_url, model, .. } => stt_md::llm::openai::chat(
            base_url,
            Some(&key),
            model,
            "Responde solo: ok",
            false,
            Duration::from_secs(30),
        )
        .map(|_| ()),
        Backend::Ollama { .. } => Ok(()),
    };
    let result = proven.and_then(|()| api_key::save_key(name, &key));
    match result {
        Ok(()) => api_key::show_message(
            "stt-md",
            &format!("Listo: la key de {label} funciona y quedó guardada en {}.", api_key::STORE),
        ),
        Err(e) => api_key::show_message("stt-md", &format!("No se guardó la key: {e:#}")),
    }
}

/// Rewrites `config.toml` with what `edit` makes of it, the way a hand
/// edit would have left it.
fn edit_config(edit: impl FnOnce(&str) -> anyhow::Result<String>) -> anyhow::Result<()> {
    // The file itself, not a link to it: moving the new one over a link
    // would cut the config loose from where it is really kept.
    let path = Config::config_path();
    let path = std::fs::canonicalize(&path).unwrap_or(path);
    let text = edit(&std::fs::read_to_string(&path)?)?;
    // Never leave a file the app cannot read back.
    toml::from_str::<Config>(&text)?;
    // Whole or not at all: written beside the file and moved over it, so
    // a write cut short cannot leave half a config.
    let beside = path.with_extension("toml.tmp");
    std::fs::write(&beside, text)?;
    Ok(std::fs::rename(&beside, &path)?)
}

/// What the threads behind the dictation-model buttons send back.
enum LlmNews {
    /// OpenRouter's list, or why it could not be read.
    Models(Result<Vec<Model>, String>),
    Tested(PageTest),
}

/// How long OpenRouter's list is good for, and how soon a failed read is
/// tried again.
const MODELS_FRESH: Duration = Duration::from_secs(3600);
const MODELS_RETRY: Duration = Duration::from_secs(60);
/// The list is a convenience: the window does not wait long for it.
const MODELS_TIMEOUT: Duration = Duration::from_secs(8);

/// What «Probar» sends through the cleanup: a dictation with the filler, the
/// repetition and the false start a real one has.
const TEST_DICTATION: &str = "eh bueno entonces mañana a las diez nos juntamos no perdón a las once \
para revisar el el informe y este ver qué falta ya";

/// Cleans the sample with the first model of the chain, timing it.
fn test_dictation_model(cfg: &Config, backend: &Backend, instructions: Option<&str>) -> PageTest {
    use dictation::{polish, prompt};
    let context = prompt::AppContext { app: "Notas".to_string(), ..prompt::AppContext::default() };
    let request = prompt::polish_prompt(instructions, TEST_DICTATION, &context, &cfg.dictation.vocabulary);
    let asked = Instant::now();
    let answer = polish::polish_with(std::slice::from_ref(backend), cfg, &request, TEST_DICTATION);
    let took = seconds_es(asked.elapsed().as_millis() as u64);
    let model = backend.model().to_string();
    let thinking = answer.as_ref().map_or("none", |polished| polished.thinking);
    println!("[stt-md] dictation model test: llm={model} polish={took} thinking={thinking} ok={}", answer.is_ok());
    match answer {
        Ok(polished) => match prompt::clean_reply(&polished.text, TEST_DICTATION) {
            Some(text) => PageTest {
                model,
                took,
                text,
                reasoned: polished.reasoned,
                thinking: polished.thinking,
                ..PageTest::default()
            },
            None => PageTest {
                model,
                took,
                error: "El modelo respondió otra cosa en vez de limpiar el texto; en un dictado se pegaría la transcripción.".to_string(),
                reasoned: polished.reasoned,
                thinking: polished.thinking,
                ..PageTest::default()
            },
        },
        Err(error) => PageTest { model, took, error, ..PageTest::default() },
    }
}

#[cfg(target_os = "macos")]
fn show_fatal_alert(msg: &str) {
    let script = format!(
        "display alert \"stt-md no pudo iniciar\" message \"{}\" as critical",
        msg.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let _ = Command::new("osascript").args(["-e", &script]).status();
}

#[cfg(windows)]
fn show_fatal_alert(msg: &str) {
    stt_md::windows::message_box(
        "stt-md no pudo iniciar",
        &format!("{msg}\n\nEl registro está en {}", paths::log_file().display()),
        true,
    );
}

#[cfg(not(any(target_os = "macos", windows)))]
fn show_fatal_alert(_msg: &str) {}

/// Opens a file, a folder or a link with whatever the system has for it.
#[cfg(target_os = "macos")]
fn launch(target: &std::ffi::OsStr) -> bool {
    Command::new("open").arg(target).status().is_ok_and(|s| s.success())
}

/// Explorer opens folders itself and hands files and links to their app.
/// Its exit code says nothing, so only failing to start it counts.
#[cfg(windows)]
fn launch(target: &std::ffi::OsStr) -> bool {
    stt_md::windows::hidden("explorer.exe").arg(target).spawn().is_ok()
}

#[cfg(not(any(target_os = "macos", windows)))]
fn launch(target: &std::ffi::OsStr) -> bool {
    Command::new("xdg-open").arg(target).status().is_ok_and(|s| s.success())
}

fn open(target: &Path) {
    if !launch(target.as_os_str()) {
        eprintln!("[stt-md] could not open {}", target.display());
    }
}

/// Shows a file selected in its folder: Finder, or Explorer.
fn reveal(path: &Path) {
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg("-R").arg(path).status();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer wants the comma glued to the quoted path, which the usual
        // quoting of arguments would not leave alone.
        let _ = stt_md::windows::hidden("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    open(path.parent().unwrap_or(path));
}

/// Opens the config in a text editor, whatever claims `.toml` or not.
fn edit_config_file() {
    let path = Config::config_path();
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg("-t").arg(&path).status();
    #[cfg(windows)]
    let _ = Command::new("notepad.exe").arg(&path).spawn();
    #[cfg(not(any(target_os = "macos", windows)))]
    open(&path);
}

/// Opens a note where it is meant to be read: in Obsidian when it lives in a
/// vault, with whatever handles Markdown otherwise.
fn open_note(path: &Path, cfg: &Config) {
    if cfg.output_mode == OutputMode::Obsidian && path.starts_with(&cfg.vault_root) {
        let url = format!("obsidian://open?path={}", percent_encode(&path.to_string_lossy()));
        if launch(std::ffi::OsStr::new(&url)) {
            return;
        }
    }
    open(path);
}

/// Shows the app in the Dock and Cmd-Tab while its window is open, and only
/// in the menubar otherwise. Elsewhere the window has its own taskbar entry.
#[cfg(target_os = "macos")]
fn show_in_dock(target: &EventLoopWindowTarget<()>, shown: bool) {
    target.set_activation_policy_at_runtime(if shown { ActivationPolicy::Regular } else { ActivationPolicy::Accessory });
}

#[cfg(not(target_os = "macos"))]
fn show_in_dock(_target: &EventLoopWindowTarget<()>, _shown: bool) {}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok())
                .filter_map(|e| e.metadata().ok())
                .filter(|m| m.is_file())
                .map(|m| m.len())
                .sum()
        })
        .unwrap_or(0)
}

/// What a recording is capturing, as the menu and the window word it.
fn source_label(used_system: bool, video: bool) -> &'static str {
    match (used_system, video) {
        (true, true) => "mic + sistema + pantalla",
        (true, false) => "mic + sistema",
        (false, true) => "solo mic + pantalla",
        (false, false) => "solo mic",
    }
}

fn mmss(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

fn duration_min(started: DateTime<Local>, ended: DateTime<Local>) -> i64 {
    (ended - started).num_minutes().max(1)
}

/// Why a recording is being stopped.
#[derive(Debug, Clone, Copy, PartialEq)]
enum StopReason {
    User,
    MaxHours,
    /// Nobody spoke for the configured time; the meeting ended at the last voice.
    Silence,
}

/// The recording in progress and the queue entry that will outlive it.
struct ActiveRecording {
    session: RecordingSession,
    job: Job,
    used_system: bool,
    /// Whether the screen is being recorded too.
    video: bool,
    silence_notified: bool,
    remote_missing_notified: bool,
}

/// The whisper model while it is being fetched, or why it could not be.
#[derive(Debug, Clone, PartialEq)]
enum ModelFetch {
    Downloading(model_download::Progress),
    Failed(String),
}

/// The job the worker is on, as the menubar shows it.
struct InProgress {
    job: Job,
    label: String,
    stage: Stage,
}

struct App {
    cfg: SharedConfig,
    cfg_mtime: Option<SystemTime>,
    menu: AppMenu,
    tray: Option<TrayIcon>,
    /// Whether the menubar shows the recording icon.
    recording_icon: bool,

    state: Arc<Mutex<AppState>>,
    recording: Option<ActiveRecording>,
    current_event: calendar_reminder::CurrentEvent,
    /// What the next recording captures, as picked in the menu.
    capture_mode: CaptureMode,
    video_supported: bool,

    queue_dir: std::path::PathBuf,
    job_tx: Sender<Job>,
    job_events: Receiver<JobEvent>,
    /// Jobs handed to the worker that have not finished yet.
    queued: usize,
    in_progress: Option<InProgress>,
    failed: Vec<Job>,

    /// Kept alive: dropping it unregisters the shortcut.
    _hotkey: Option<GlobalHotKeyManager>,
    hotkey_label: Option<String>,
    menu_rx: Receiver<MenuId>,
    hotkey_rx: Receiver<()>,
    control_rx: Receiver<control::Request>,
    /// Held while recording or processing; see [`KeepAwake`].
    keep_awake: Option<KeepAwake>,
    key_tx: Sender<()>,
    key_rx: Receiver<()>,

    /// The app window, while it is open.
    window: Option<AppWindow>,
    /// The floating pill, while it is up; see `Config::recording_pill`.
    pill: Option<Pill>,

    dictation: Dictation,
    /// With the moment the key event arrived, to time what follows it.
    dictation_keys: Receiver<(DictationKey, Instant)>,
    dictation_events: Receiver<DictationEvent>,
    /// `None` when the shortcut is turned off or its key does not parse.
    dictation_hotkey: Option<Hotkey>,
    dictation_stage: Option<DictationStage>,
    /// Kept between dictations, hidden; made when the app starts.
    dictation_pill: Option<DictationPill>,
    dictation_pill_tried: bool,
    /// On screen, fading away or not.
    dictation_pill_up: bool,
    /// When the fading capsule's window is to be put away.
    dictation_pill_leaving: Option<Instant>,
    /// The stage, second and transcript the capsule was last told.
    dictation_pill_drawn: Option<(DictationStage, u64, bool)>,
    /// Only with `dictation.announce_ms`: when the recorder is due.
    dictation_announce: Option<Instant>,
    /// When the key of the dictation under way went down.
    dictation_key_at: Option<Instant>,
    /// What whisper heard, while the language model cleans it.
    dictation_raw: Option<String>,
    /// Levels sent to the capsule in this dictation, for the log.
    dictation_meter_pushes: u32,
    /// When the last one was sent.
    dictation_level_at: Option<Instant>,
    /// Held while a dictation is under way; see [`KeepAwake::responsive`].
    dictation_awake: Option<KeepAwake>,
    /// The key that dictates, as the window names it.
    dictation_key: Option<&'static str>,
    /// The history the page was last given, so `dictation_copy:<i>` finds
    /// its text.
    dictations: Vec<dictation::history::Entry>,
    /// The first model the cleanup asks, read when the config or a key
    /// changes: finding it out looks in the Keychain, too slow for a redraw.
    dictation_backend: Option<Backend>,
    dictation_has_key: bool,
    dictation_stats: Vec<PageModelStat>,
    dictation_test: Option<PageTest>,
    /// OpenRouter's models, once read.
    openrouter_models: Vec<Model>,
    openrouter_failed: bool,
    openrouter_asked: Option<Instant>,
    llm_tx: Sender<LlmNews>,
    llm_rx: Receiver<LlmNews>,
    ui_tx: Sender<String>,
    ui_rx: Receiver<String>,
    /// Wakes the loop from the page's message handler.
    proxy: EventLoopProxy<()>,
    /// Asked for from places that have no window target, or (closing) from
    /// inside the webview's own handler; `tick` acts on them.
    open_window: bool,
    close_window: bool,
    /// The notes and recordings the page was last given, so `note:<i>` and
    /// `recording:<i>` find their paths.
    library: Library,
    /// The lists are read on another thread: every note in the folder is a
    /// lot of files to open from the loop the menubar depends on.
    library_tx: Sender<(u64, Library)>,
    library_rx: Receiver<(u64, Library)>,
    /// Number of the latest read asked for; an older one arriving late is dropped.
    library_seq: u64,
    /// Set while a new window has not been seen to be key yet.
    window_shown_at: Option<Instant>,
    /// What the Resumen and Ajustes items say, kept for the window: reading
    /// the Keychain or sizing a folder on every redraw would be wasteful.
    summary_text: String,
    spend_text: String,
    has_key: bool,
    /// The provider the key buttons are about ("Gemini", "openrouter.ai");
    /// empty when no model in use takes a key.
    key_provider: String,
    recordings_text: String,
    /// Set by the first `quit`, which the loop's last event would repeat.
    has_quit: bool,
    /// `None` once the whisper model is on disk.
    model_fetch: Arc<Mutex<Option<ModelFetch>>>,

    last_redraw: Instant,
    last_config_check: Instant,
    last_spend_refresh: Instant,
    /// `None` until the first sweep, which runs at launch.
    last_vault_sync: Option<Instant>,
    vault_syncing: Arc<AtomicBool>,
}

fn run() -> anyhow::Result<()> {
    let cfg = Config::load_or_init()?;
    println!("[stt-md] config loaded from {}", Config::config_path().display());
    match cfg.output_mode {
        OutputMode::Obsidian => println!("[stt-md] mode: obsidian → {}", cfg.vault_root.display()),
        OutputMode::Simple => println!("[stt-md] mode: simple   → {}", cfg.output_dir.display()),
    }
    // The model is not checked here: a missing one is downloaded with the
    // window open, instead of the app refusing to start.
    cfg.validate_output()?;
    // Held for the life of the process: the event loop below never returns.
    let Some(_instance_lock) = claim_single_instance()? else {
        // Opening the app while it runs is a request to see it.
        match control::send(&paths::socket_path(), control::Command::Show) {
            Ok(reply) => println!("[stt-md] already running ({reply}), exiting"),
            Err(e) => println!("[stt-md] already running, exiting (window not shown: {e:#})"),
        }
        return Ok(());
    };

    let mut event_loop = EventLoopBuilder::<()>::with_user_event().build();
    // Whatever happens off the main thread wakes the loop through this
    // instead of waiting for its timer: an idle menubar app is napped by
    // macOS, and a napped timer made a `start` take ten seconds to be heard.
    let proxy = event_loop.create_proxy();
    let wake = {
        let proxy = proxy.clone();
        move || {
            let _ = proxy.send_event(());
        }
    };
    let notifications_rx = notifications::route_to_main_thread({
        let proxy = proxy.clone();
        move || {
            let _ = proxy.send_event(());
        }
    });
    // Accessory = sin ícono en el Dock ni en Cmd-Tab; solo vive en la menubar.
    // tao fuerza Regular por defecto, pisando el LSUIElement del Info.plist.
    #[cfg(target_os = "macos")]
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    #[cfg(not(target_os = "macos"))]
    let _ = &mut event_loop;

    // The shortcut has to be registered from the main thread, with the event
    // loop already created.
    let (hotkey_manager, hotkey_label) = register_hotkey(&cfg.hotkey);
    notifications::set_start_hint(match &hotkey_label {
        Some(keys) if cfg!(target_os = "macos") => format!("Pulsa {keys} o usa el menú STT para grabar."),
        Some(keys) => format!("Pulsa {keys} o usa el ícono de stt-md en la bandeja para grabar."),
        None => String::new(),
    });

    let state = Arc::new(Mutex::new(AppState::Idle));
    let current_event: calendar_reminder::CurrentEvent = Arc::new(Mutex::new(None));
    if cfg.meeting_reminder {
        meeting_detector::spawn(state.clone(), cfg.meeting_reminder_apps.clone());
        calendar_reminder::spawn(state.clone(), current_event.clone());
    }

    let (menu_tx, menu_rx) = unbounded();
    MenuEvent::set_event_handler(Some({
        let wake = wake.clone();
        move |event: MenuEvent| {
            let _ = menu_tx.send(event.id);
            wake();
        }
    }));
    let (hotkey_tx, hotkey_rx) = unbounded();
    GlobalHotKeyEvent::set_event_handler(Some({
        let wake = wake.clone();
        move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                let _ = hotkey_tx.send(());
                wake();
            }
        }
    }));
    let (control_tx, control_rx) = unbounded();
    let served = control::serve(&paths::socket_path(), {
        let wake = wake.clone();
        move |request| {
            let _ = control_tx.send(request);
            wake();
        }
    });
    if let Err(e) = served {
        eprintln!("[stt-md] control socket unavailable: {e:#}");
    }

    let cfg_mtime = config_mtime();
    let hotkey_text = hotkey_label.is_some().then_some(cfg.hotkey.as_str());
    let video_supported = recording::video_supported();
    let capture_mode = match CaptureMode::load() {
        CaptureMode::AudioVideo if !video_supported => CaptureMode::Audio,
        mode => mode,
    };
    println!("[stt-md] capture mode: {}", capture_mode.word());
    let menu = AppMenu::new(hotkey_text, capture_mode, video_supported)?;
    let cfg: SharedConfig = Arc::new(RwLock::new(Arc::new(cfg)));

    let queue_dir = paths::queue_dir();
    let (events_tx, job_events) = unbounded();
    let job_tx = jobs::spawn_worker(queue_dir.clone(), cfg.clone(), move |event| {
        let _ = events_tx.send(event);
        wake();
    });
    // The key dialog blocks while open, so it runs off the main thread and
    // reports back here; menu items can only be touched from the event loop.
    let (key_tx, key_rx) = unbounded::<()>();
    let (ui_tx, ui_rx) = unbounded::<String>();
    let (llm_tx, llm_rx) = unbounded::<LlmNews>();
    let (library_tx, library_rx) = unbounded::<(u64, Library)>();

    let (dictation_events_tx, dictation_events) = unbounded();
    let dictation = Dictation::new(dictation::history::Store::new(paths::dictation_dir()), {
        let proxy = proxy.clone();
        move |event| {
            let _ = dictation_events_tx.send(event);
            let _ = proxy.send_event(());
        }
    });
    let (dictation_keys_tx, dictation_keys) = unbounded();
    let dictation_hotkey = start_dictation_hotkey(&cfg.read().dictation, {
        let proxy = proxy.clone();
        move |command| {
            let _ = dictation_keys_tx.send((command, Instant::now()));
            let _ = proxy.send_event(());
        }
    });

    let mut app = App {
        cfg,
        cfg_mtime,
        tray: Some(menu.build_tray()?),
        menu,
        recording_icon: false,
        state,
        recording: None,
        current_event,
        capture_mode,
        video_supported,
        queue_dir,
        job_tx,
        job_events,
        queued: 0,
        in_progress: None,
        failed: Vec::new(),
        _hotkey: hotkey_manager,
        hotkey_label,
        menu_rx,
        hotkey_rx,
        control_rx,
        keep_awake: None,
        key_tx,
        key_rx,
        window: None,
        pill: None,
        dictation,
        dictation_keys,
        dictation_events,
        dictation_hotkey,
        dictation_stage: None,
        dictation_pill: None,
        dictation_pill_tried: false,
        dictation_pill_up: false,
        dictation_pill_leaving: None,
        dictation_pill_drawn: None,
        dictation_announce: None,
        dictation_key_at: None,
        dictation_raw: None,
        dictation_meter_pushes: 0,
        dictation_level_at: None,
        dictation_awake: None,
        dictation_key: None,
        dictations: Vec::new(),
        dictation_backend: None,
        dictation_has_key: false,
        dictation_stats: Vec::new(),
        dictation_test: None,
        openrouter_models: Vec::new(),
        openrouter_failed: false,
        openrouter_asked: None,
        llm_tx,
        llm_rx,
        library: Library::default(),
        library_tx,
        library_rx,
        library_seq: 0,
        window_shown_at: None,
        ui_tx,
        ui_rx,
        proxy,
        open_window: false,
        close_window: false,
        summary_text: String::new(),
        spend_text: String::new(),
        has_key: false,
        key_provider: String::new(),
        recordings_text: String::new(),
        has_quit: false,
        model_fetch: Arc::new(Mutex::new(None)),
        last_redraw: Instant::now() - REDRAW,
        last_config_check: Instant::now(),
        last_spend_refresh: Instant::now(),
        last_vault_sync: None,
        vault_syncing: Arc::new(AtomicBool::new(false)),
    };
    app.dictation_key = app
        .dictation_hotkey
        .as_ref()
        .and_then(|_| TriggerKey::parse(&app.config().dictation.key))
        .map(TriggerKey::label);
    if app.dictation_hotkey.is_some() {
        sounds::dictation::prepare();
        let cfg = app.config();
        if cfg.dictation.preload_model {
            app.dictation.preload(cfg.dictation_whisper_model_path());
        }
    }
    let keep_audio_days = app.config().dictation.keep_audio_days;
    app.dictation.store().sweep_audio(keep_audio_days, SystemTime::now());
    app.refresh_summary_items();
    app.refresh_recent();
    app.refresh_recordings_item();
    app.resume_queue();
    // A first launch has things to finish before the first meeting, and a
    // tray icon alone does not say so.
    let model_missing = app.config().missing_model().is_some();
    if model_missing {
        app.download_model();
    }
    if model_missing || app.needs_key() && !cfg!(target_os = "macos") {
        app.open_window = true;
    }

    event_loop.run(move |event, target, control_flow| {
        match event {
            // Once per turn of the loop, after whatever woke it was delivered.
            Event::MainEventsCleared => {}
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                app.close_requested(window_id);
                return;
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::ThemeChanged(theme),
                ..
            } => {
                app.theme_changed(window_id, theme);
                return;
            }
            // The app was opened again while running: Spotlight, Finder or a
            // click on its Dock icon. macOS hands that to the running copy
            // instead of starting a second one.
            Event::Reopen { .. } => {
                app.open_window = true;
                return;
            }
            // Quit from the Dock ends the loop without passing through
            // `tick`; a recording in progress still has to be put away.
            Event::LoopDestroyed => {
                app.quit();
                return;
            }
            _ => return,
        }
        notifications::show_pending(&notifications_rx);
        if app.tick(target) {
            *control_flow = ControlFlow::Exit;
            return;
        }
        let sleep = if app.dictation_announce.is_some() || app.dictation_pill_leaving.is_some() {
            // The recorder is due, or due to go, in a fraction of a second.
            Duration::from_millis(40)
        } else if app.dictation.is_listening() {
            // The capsule draws its bars at the screen's pace and eases
            // toward the level it was last told; told less often than
            // this, the bars lag behind the voice.
            TICK_DICTATION
        } else if app.has_meter() {
            TICK_METER
        } else if app.is_busy() {
            TICK_BUSY
        } else {
            TICK_IDLE
        };
        *control_flow = ControlFlow::WaitUntil(Instant::now() + sleep);
    });
}

fn register_hotkey(spec: &str) -> (Option<GlobalHotKeyManager>, Option<String>) {
    let spec = spec.trim();
    if spec.is_empty() {
        return (None, None);
    }
    let registered = spec
        .parse::<HotKey>()
        .map_err(|e| e.to_string())
        .and_then(|hotkey| {
            let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
            manager.register(hotkey).map_err(|e| e.to_string())?;
            Ok(manager)
        });
    match registered {
        Ok(manager) => {
            let label = pretty_hotkey(spec);
            println!("[stt-md] global shortcut {label} registered");
            (Some(manager), Some(label))
        }
        Err(e) => {
            eprintln!("[stt-md] could not register the shortcut «{spec}»: {e}");
            (None, None)
        }
    }
}

/// Starts listening for the dictation key, when the config has one.
fn start_dictation_hotkey(
    cfg: &dictation::settings::DictationConfig,
    on_command: impl Fn(DictationKey) + Send + 'static,
) -> Option<Hotkey> {
    if !cfg.enabled {
        println!("[stt-md] dictation is turned off in the config");
        return None;
    }
    let Some(key) = TriggerKey::parse(&cfg.key) else {
        eprintln!("[stt-md] dictation key «{}» is not a modifier key; the shortcut is off", cfg.key);
        return None;
    };
    Some(dictation_os::listen(
        key,
        Duration::from_millis(cfg.tap_ms),
        Duration::from_millis(cfg.chord_ms),
        on_command,
    ))
}

fn config_mtime() -> Option<SystemTime> {
    std::fs::metadata(Config::config_path()).and_then(|m| m.modified()).ok()
}

impl App {
    fn config(&self) -> Arc<Config> {
        self.cfg.read().clone()
    }

    /// One pass of the event loop. Returns `true` to quit.
    fn tick(&mut self, target: &EventLoopWindowTarget<()>) -> bool {
        // First, so a quit from the menu or the socket sees a job the worker
        // has just finished as finished.
        while let Ok(event) = self.job_events.try_recv() {
            self.handle_job_event(event);
        }
        while let Ok(id) = self.menu_rx.try_recv() {
            if let Some(action) = self.menu.action_for(&id)
                && self.handle(action)
            {
                return true;
            }
        }
        while self.hotkey_rx.try_recv().is_ok() {
            self.toggle();
        }
        // Made ahead of the first dictation, which then only has to show it.
        if self.config().dictation.enabled {
            self.open_dictation_pill(target);
        }
        while let Ok((command, at)) = self.dictation_keys.try_recv() {
            self.handle_dictation_key(command, at, target);
        }
        while let Ok(event) = self.dictation_events.try_recv() {
            self.handle_dictation_event(event);
        }
        while let Ok(request) = self.control_rx.try_recv() {
            if request.command == control::Command::Quit {
                // Answer first: `quit` ends by waiting for the log, which
                // also gives the reply time to reach the client.
                let _ = request.reply.send("cerrando".to_string());
                self.quit();
                return true;
            }
            let reply = self.handle_command(request.command);
            let _ = request.reply.send(reply);
        }
        while self.key_rx.try_recv().is_ok() {
            self.refresh_summary_items();
        }
        while let Ok(news) = self.llm_rx.try_recv() {
            match news {
                LlmNews::Models(Ok(models)) => {
                    self.openrouter_models = models;
                    self.openrouter_failed = false;
                }
                LlmNews::Models(Err(e)) => {
                    eprintln!("[stt-md] OpenRouter's model list could not be read: {e}");
                    self.openrouter_failed = self.openrouter_models.is_empty();
                }
                LlmNews::Tested(test) => self.dictation_test = Some(test),
            }
            self.last_redraw = Instant::now() - REDRAW;
        }
        while let Ok(message) = self.ui_rx.try_recv() {
            if let Some(command) = UiCommand::parse(&message)
                && self.handle_ui(command)
            {
                return true;
            }
        }
        while let Ok((seq, library)) = self.library_rx.try_recv() {
            if seq == self.library_seq {
                self.library = library;
                if let Some(window) = &self.window {
                    window.library(&self.library);
                }
            }
        }
        if std::mem::take(&mut self.close_window) {
            self.hide_window(target);
        }
        if std::mem::take(&mut self.open_window) {
            self.show_window(target);
        }
        self.log_window_once_key();
        self.sync_pill(target);
        self.sync_dictation_pill(target);
        self.push_level();

        self.watch_recording();

        if self.last_config_check.elapsed() >= CONFIG_CHECK {
            self.last_config_check = Instant::now();
            self.reload_config_if_changed();
            let idle = Duration::from_secs(self.config().dictation.unload_after_min * 60);
            self.dictation.unload_idle_model(idle);
        }
        // `resummarize` and `--selftest` spend from other processes too, so
        // the menu rereads the ledger now and then.
        if self.last_spend_refresh.elapsed() >= SPEND_REFRESH {
            self.last_spend_refresh = Instant::now();
            self.refresh_spend_item();
        }
        self.sync_vault_if_due();
        if self.last_redraw.elapsed() >= REDRAW {
            self.redraw();
        }
        self.dictation_awake = match (self.dictation.is_busy(), self.dictation_awake.take()) {
            (true, held) => held.or_else(|| Some(KeepAwake::responsive("dictando"))),
            (false, _) => None,
        };
        self.keep_awake = match (self.is_busy(), self.keep_awake.take()) {
            (true, held) => held.or_else(|| Some(KeepAwake::begin("grabando o procesando una reunión"))),
            (false, _) => None,
        };
        false
    }

    /// Recording with the window or the pill showing the microphone level,
    /// or a dictation on its way: its pill has a meter and a stage to show.
    fn has_meter(&self) -> bool {
        self.recording.is_some() && (self.window.is_some() || self.pill.is_some()) || self.dictation.is_busy()
    }

    // --- dictation ---------------------------------------------------------

    fn handle_dictation_key(&mut self, command: DictationKey, at: Instant, target: &EventLoopWindowTarget<()>) {
        match command {
            DictationKey::Start => self.start_dictation(at, target),
            DictationKey::Stop => self.stop_dictation(),
            // The key was the start of an ordinary shortcut: whatever was
            // shown goes away at once and without a sound.
            DictationKey::Cancel => {
                self.dictation.cancel();
                self.dictation_announce = None;
                self.dictation_stage = None;
                self.put_away_dictation_pill();
            }
        }
    }

    /// A meeting being recorded is left alone: the dictation opens its own
    /// stream on the microphone and never touches the meeting's session.
    /// `key_at` is when the key went down.
    fn start_dictation(&mut self, key_at: Instant, target: &EventLoopWindowTarget<()>) {
        let cfg = self.config();
        // The listener was installed at launch; the config may have turned
        // dictation off since.
        if !cfg.dictation.enabled {
            if let Some(hotkey) = &self.dictation_hotkey {
                hotkey.reset();
            }
            return;
        }
        let picked = std::fs::read_to_string(paths::dictation_mode_file()).ok();
        // Asked now, while the app the text is meant for is still in front.
        let front = dictation_os::frontmost_app();
        self.dictation_raw = None;
        self.dictation_key_at = Some(key_at);
        let wait = Duration::from_millis(cfg.dictation.announce_ms);
        // Before the microphone is opened, which takes longer than either:
        // the key has to feel answered the moment it goes down.
        if wait.is_zero() {
            self.announce_dictation(target);
        }
        let opening = Instant::now();
        match self.dictation.start(cfg, picked.as_deref(), front) {
            Ok(()) => {
                println!(
                    "[stt-md] dictation start: mic_open={}ms key_to_listening={}ms",
                    opening.elapsed().as_millis(),
                    key_at.elapsed().as_millis()
                );
                self.dictation_stage = Some(DictationStage::Listening);
                if !wait.is_zero() {
                    self.dictation_announce = Some(Instant::now() + wait);
                }
            }
            Err(e) => {
                eprintln!("[stt-md] could not start a dictation: {e:#}");
                notifications::dictation_unavailable(&format!("{e:#}"));
                self.put_away_dictation_pill();
                if let Some(hotkey) = &self.dictation_hotkey {
                    hotkey.reset();
                }
            }
        }
    }

    /// Shows the floating recorder and plays the start sound. The times
    /// logged run from the key going down to each call returning, which is
    /// as close to "seen" and "heard" as the app can tell.
    fn announce_dictation(&mut self, target: &EventLoopWindowTarget<()>) {
        let key_at = self.dictation_key_at.unwrap_or_else(Instant::now);
        self.open_dictation_pill(target);
        if let Some(pill) = &self.dictation_pill {
            pill.state(DictationStage::Listening.word(), &dictation_timer(0), None);
            pill.level(0.0);
            pill.show();
        }
        self.dictation_pill_up = true;
        self.dictation_pill_leaving = None;
        self.dictation_pill_drawn = None;
        self.dictation_meter_pushes = 0;
        self.dictation_level_at = None;
        println!("[stt-md] dictation start: key_to_pill={}ms", key_at.elapsed().as_millis());
        // Its own thread logs `key_to_sound` once the sound has started.
        if self.config().dictation.sounds && self.recording.is_none() {
            sounds::dictation::play_start(key_at);
        }
    }

    /// Makes the floating recorder, hidden, if there is none yet. Tried
    /// once: a web view that could not be made will not be the next time.
    fn open_dictation_pill(&mut self, target: &EventLoopWindowTarget<()>) {
        if self.dictation_pill.is_some() || std::mem::replace(&mut self.dictation_pill_tried, true) {
            return;
        }
        let opened = DictationPill::open(target, |message| {
            // "meter:<levels received>:<frames drawn>", once per dictation:
            // tells a meter that was not fed from one that was not drawn.
            if let Some((pushes, frames)) = message.strip_prefix("meter:").and_then(|m| m.split_once(':')) {
                println!("[stt-md] dictation pill: levels_received={pushes} frames_drawn={frames}");
            }
        });
        match opened {
            Ok(pill) => self.dictation_pill = Some(pill),
            Err(e) => eprintln!("[stt-md] could not open the dictation pill: {e:#}"),
        }
    }

    /// Off the screen now, with no fade: for a key press that was not a
    /// dictation after all.
    fn put_away_dictation_pill(&mut self) {
        if let Some(pill) = &self.dictation_pill {
            pill.state("fuera", "", None);
            pill.hide();
        }
        self.dictation_pill_up = false;
        self.dictation_pill_leaving = None;
        self.dictation_pill_drawn = None;
    }

    fn stop_dictation(&mut self) {
        if !self.dictation.is_listening() {
            return;
        }
        self.dictation.stop();
        self.dictation_announce = None;
        self.dictation_stage = Some(DictationStage::Transcribing);
        self.play_dictation_sound(sounds::dictation::play_stop);
        println!("[stt-md] dictation pill: levels_sent={}", self.dictation_meter_pushes);
    }

    /// Not while a meeting is being recorded: the sound would go into it.
    fn play_dictation_sound(&self, play: fn()) {
        if self.config().dictation.sounds && self.recording.is_none() {
            play();
        }
    }

    fn handle_dictation_event(&mut self, event: DictationEvent) {
        match event {
            DictationEvent::Stage(stage) => {
                // A stage of the dictation that just ended must not replace
                // "escuchando" of one started right after it.
                if !self.dictation.is_listening() || stage == DictationStage::Listening {
                    self.dictation_stage = Some(stage);
                }
            }
            DictationEvent::Raw(text) => {
                if !self.dictation.is_listening() {
                    self.dictation_raw = Some(text);
                }
            }
            DictationEvent::Done(outcome) => {
                match &outcome {
                    Outcome::Pasted | Outcome::Silent => {}
                    Outcome::OnPasteboard => notifications::dictation_on_pasteboard(),
                    Outcome::Failed(error) => notifications::dictation_failed(error),
                }
                self.reload_dictations();
                self.dictation_raw = None;
                self.dictation_stage = match (self.dictation.is_listening(), self.dictation.is_busy()) {
                    (true, _) => Some(DictationStage::Listening),
                    (false, true) => Some(DictationStage::Transcribing),
                    (false, false) => None,
                };
            }
        }
    }

    /// Keeps the floating recorder's timer, meter and stage current while
    /// there is a dictation to show, and lets it fade away after. Also
    /// where a dictation left running is stopped.
    fn sync_dictation_pill(&mut self, target: &EventLoopWindowTarget<()>) {
        if self.dictation.is_listening() {
            let limit = Duration::from_secs(self.config().dictation.max_secs.max(1));
            if self.dictation.elapsed() >= limit {
                println!("[stt-md] dictation reached {}s; stopping it", limit.as_secs());
                self.stop_dictation();
                if let Some(hotkey) = &self.dictation_hotkey {
                    hotkey.reset();
                }
            }
        }
        let Some(stage) = self.dictation_stage.filter(|_| self.dictation.is_busy()) else {
            // Over: the capsule fades, and its window goes once it has.
            match self.dictation_pill_leaving {
                None if self.dictation_pill_up => {
                    if let Some(pill) = &self.dictation_pill {
                        pill.state("fuera", "", None);
                    }
                    self.dictation_pill_leaving = Some(Instant::now() + DICTATION_PILL_LEAVE);
                }
                Some(due) if Instant::now() >= due => self.put_away_dictation_pill(),
                _ => {}
            }
            return;
        };
        match self.dictation_announce {
            Some(due) if Instant::now() < due => return,
            Some(_) => {
                self.dictation_announce = None;
                self.announce_dictation(target);
            }
            None => {}
        }
        let Some(pill) = &self.dictation_pill else {
            return;
        };
        let listening = self.dictation.is_listening();
        let raw = self
            .dictation_raw
            .as_deref()
            .filter(|_| stage == DictationStage::Polishing && self.config().dictation.show_raw_in_pill);
        // The page is told only what changed: this runs thirty times a second.
        let drawn = (stage, self.dictation.elapsed().as_secs(), raw.is_some());
        if self.dictation_pill_drawn != Some(drawn) {
            self.dictation_pill_drawn = Some(drawn);
            pill.state(stage.word(), &dictation_timer(drawn.1), raw);
        }
        // One level a frame and no more. Telling the page wakes this loop
        // again, so without the wait every level sent asked for the next:
        // twenty thousand a second, each a script for the web view to run.
        if listening && self.dictation_level_at.is_none_or(|at| at.elapsed() >= LEVEL_EVERY) {
            self.dictation_level_at = Some(Instant::now());
            pill.level(self.dictation.level());
            self.dictation_meter_pushes += 1;
        }
    }

    fn push_level(&self) {
        let Some(active) = self.recording.as_ref() else {
            return;
        };
        let level = active.session.mic_level();
        if let Some(window) = &self.window {
            window.level(level);
        }
        if let Some(pill) = &self.pill {
            pill.level(level);
        }
    }

    /// The pill is up while recording with the window closed, when the
    /// config asks for it.
    fn sync_pill(&mut self, target: &EventLoopWindowTarget<()>) {
        let wanted =
            self.recording.is_some() && self.window.is_none() && self.config().recording_pill;
        if !wanted {
            self.pill = None;
            return;
        }
        if self.pill.is_some() {
            return;
        }
        let (tx, proxy) = (self.ui_tx.clone(), self.proxy.clone());
        let opened = Pill::open(target, move |message| {
            let _ = tx.send(message);
            let _ = proxy.send_event(());
        });
        match opened {
            Ok(pill) => {
                pill.push(&self.page_state());
                self.pill = Some(pill);
            }
            Err(e) => eprintln!("[stt-md] could not open the recording pill: {e:#}"),
        }
    }

    /// Recording, or with meetings still to turn into notes. A dictation
    /// does not count: it is over in seconds and holds nothing a sleeping
    /// Mac would lose.
    fn is_busy(&self) -> bool {
        self.recording.is_some() || self.queued > 0
    }

    /// Returns `true` when the action is to quit.
    fn handle(&mut self, action: Action) -> bool {
        let cfg = self.config();
        match action {
            Action::ShowWindow => self.open_window = true,
            Action::Toggle => self.toggle(),
            Action::SetCaptureMode(mode) => self.set_capture_mode(mode),
            Action::OpenNote(path) => open_note(&path, &cfg),
            Action::Reveal(path) => reveal(&path),
            Action::Retry(job) => self.retry(job),
            Action::ShowNotesFolder => open(cfg.notes_root()),
            Action::EditConfig => edit_config_file(),
            Action::OpenLog => open(&paths::log_file()),
            Action::ShowRecordings => open(&paths::recordings_dir()),
            Action::ConfigureKey => {
                let tx = self.key_tx.clone();
                if let Some(backend) = key_backend(&cfg) {
                    thread::spawn(move || {
                        configure_key(&backend);
                        let _ = tx.send(());
                    });
                }
            }
            Action::RemoveKey => {
                let name = key_backend(&cfg).and_then(|b| b.key_name().map(str::to_string));
                match api_key::delete_key(name.as_deref().unwrap_or_default()) {
                    Ok(()) => api_key::show_message("stt-md", &format!("Listo: la API key se borró de {}.", api_key::STORE)),
                    Err(e) => api_key::show_message("stt-md", &format!("No se pudo borrar: {e:#}")),
                }
                self.refresh_summary_items();
            }
            Action::Quit => {
                self.quit();
                return true;
            }
        }
        false
    }

    /// A click in the window. Returns `true` when it is to quit.
    fn handle_ui(&mut self, command: UiCommand) -> bool {
        match command {
            UiCommand::Ready => {
                if let Some(window) = &self.window {
                    window.library(&self.library);
                }
                self.reload_dictations();
                self.ask_openrouter_models();
            }
            UiCommand::DictationLlm(preset, model) => self.set_dictation_llm(preset, &model),
            UiCommand::DictationRawPill(on) => self.set_dictation_flag("show_raw_in_pill", on),
            UiCommand::DownloadModel => self.download_model(),
            UiCommand::OpensAtLogin(on) => {
                #[cfg(windows)]
                if let Err(e) = stt_md::windows::set_opens_at_login(on) {
                    eprintln!("[stt-md] could not change opening at sign-in: {e:#}");
                    api_key::show_message("stt-md", &format!("No se pudo cambiar: {e:#}"));
                }
                #[cfg(not(windows))]
                let _ = on;
            }
            UiCommand::DictationKey => {
                let tx = self.key_tx.clone();
                let proxy = self.proxy.clone();
                if let Some(backend) = self.dictation_backend.clone() {
                    thread::spawn(move || {
                        configure_key(&backend);
                        let _ = tx.send(());
                        let _ = proxy.send_event(());
                    });
                }
            }
            UiCommand::DictationRemoveKey => {
                if let Some(name) = self.dictation_backend.as_ref().and_then(Backend::key_name) {
                    match api_key::delete_key(name) {
                        Ok(()) => api_key::show_message("stt-md", &format!("Listo: la API key se borró de {}.", api_key::STORE)),
                        Err(e) => api_key::show_message("stt-md", &format!("No se pudo borrar: {e:#}")),
                    }
                }
                self.refresh_summary_items();
            }
            UiCommand::DictationTest => {
                let Some(backend) = self.dictation_backend.clone() else {
                    return false;
                };
                if self.dictation_test.as_ref().is_some_and(|t| t.running) {
                    return false;
                }
                self.dictation_test =
                    Some(PageTest { running: true, model: backend.model().to_string(), ..PageTest::default() });
                let cfg = self.config();
                let picked = std::fs::read_to_string(paths::dictation_mode_file()).ok();
                // The instructions of the mode in use, so the test cleans
                // the way the next dictation will.
                let instructions = cfg.dictation.active_mode(picked.as_deref()).1.prompt;
                let (tx, proxy) = (self.llm_tx.clone(), self.proxy.clone());
                thread::spawn(move || {
                    let test = test_dictation_model(&cfg, &backend, instructions.as_deref());
                    let _ = tx.send(LlmNews::Tested(test));
                    let _ = proxy.send_event(());
                });
            }
            UiCommand::DictationCopy(i) => {
                if let Some(entry) = self.dictations.get(i) {
                    dictation::controller::copy(&entry.text);
                }
                return false;
            }
            UiCommand::DictationPaste(i) => {
                if let Some(entry) = self.dictations.get(i).cloned() {
                    let settle = Duration::from_millis(self.config().dictation.restore_clipboard_ms);
                    // Off the loop: it waits for the other app to come to
                    // the front and then for the paste to land.
                    thread::spawn(move || {
                        use dictation::controller::Repasted;
                        match dictation::controller::paste_again(&entry, settle) {
                            Repasted::Pasted => {}
                            Repasted::NoPermission => notifications::dictation_on_pasteboard(),
                            Repasted::AppGone => notifications::dictation_copied(&entry.app),
                        }
                    });
                }
                return false;
            }
            UiCommand::DictationMode(name) => {
                if self.config().dictation.mode(&name).is_some() {
                    if let Err(e) = std::fs::write(paths::dictation_mode_file(), &name) {
                        eprintln!("[stt-md] could not save the dictation mode: {e}");
                    }
                    println!("[stt-md] dictation mode set to {name}");
                }
            }
            UiCommand::Permission(permission) => {
                use dictation_os::{Grant, Permission};
                // macOS only lists an app under Microphone once it has asked,
                // and it asks the first time the microphone is opened.
                if permission == Permission::Microphone && permission.state() == Grant::NotAsked {
                    let (tx, _rx) = unbounded();
                    drop(recording::mic::MicCapture::start(tx));
                }
                permission.open_settings();
            }
            UiCommand::Close => self.close_window = true,
            // The window and the pill are never up together.
            UiCommand::Drag => {
                match (&self.window, &self.pill) {
                    (Some(window), _) => window.drag(),
                    (None, Some(pill)) => pill.drag(),
                    (None, None) => {}
                }
                return false;
            }
            command => {
                if let Some(action) = command.action(&self.library.notes, &self.failed, &self.library.recordings)
                    && self.handle(action)
                {
                    return true;
                }
            }
        }
        // The page shows what its click did without waiting for the timer.
        self.redraw();
        false
    }

    /// Opens the window, or brings the open one to the front.
    fn show_window(&mut self, target: &EventLoopWindowTarget<()>) {
        // Regular first: a window made by an accessory app opens behind
        // whatever is in front and has no Dock icon or Cmd-Tab entry to find
        // it by.
        show_in_dock(target, true);
        let opening = self.window.is_none();
        if opening {
            let (tx, proxy) = (self.ui_tx.clone(), self.proxy.clone());
            let opened = AppWindow::open(target, move |message| {
                let _ = tx.send(message);
                let _ = proxy.send_event(());
            });
            match opened {
                Ok(window) => self.window = Some(window),
                Err(e) => {
                    eprintln!("[stt-md] could not open the window: {e:#}");
                    show_in_dock(target, false);
                    return;
                }
            }
        }
        if let Some(window) = &self.window {
            window.present();
            if opening {
                // Logged from `tick` once the window is key: macOS makes the
                // app active, and with it the window key, a moment after it
                // is asked.
                self.window_shown_at = Some(Instant::now());
                // Files written by other programs since the last read.
                self.reload_library();
            }
        }
        self.redraw();
    }

    fn log_window_once_key(&mut self) {
        let (Some(shown_at), Some(window)) = (self.window_shown_at, &self.window) else {
            self.window_shown_at = None;
            return;
        };
        if window.is_key() || shown_at.elapsed() >= KEY_WAIT {
            println!("[stt-md] window opened: {}", window.frame_line());
            self.window_shown_at = None;
        } else {
            // Asked again: the first request is dropped when it arrives
            // before the app is active.
            window.make_key();
        }
    }

    /// Closes the window; the app goes back to living in the menubar only.
    fn hide_window(&mut self, target: &EventLoopWindowTarget<()>) {
        if let Some(window) = self.window.take() {
            window.save_size();
            show_in_dock(target, false);
        }
    }

    fn close_requested(&mut self, id: WindowId) {
        if self.window.as_ref().is_some_and(|w| w.id() == id) {
            self.close_window = true;
        }
        if self.pill.as_ref().is_some_and(|p| p.id() == id) {
            self.pill = None;
        }
    }

    fn theme_changed(&self, id: WindowId, theme: Theme) {
        if let Some(window) = self.window.as_ref().filter(|w| w.id() == id) {
            window.set_theme(theme);
        }
        if let Some(pill) = self.pill.as_ref().filter(|p| p.id() == id) {
            pill.set_theme(theme);
        }
    }

    fn handle_command(&mut self, command: control::Command) -> String {
        use control::Command::*;
        let recording = self.recording.is_some();
        match command {
            Start(_) if recording => "ya estaba grabando".to_string(),
            Stop if !recording => "no hay grabación en curso".to_string(),
            Start(Some(CaptureMode::AudioVideo)) if !recording::video_supported() => {
                "error: grabar video necesita macOS 15 o posterior".to_string()
            }
            Start(_) | Stop | Toggle => {
                match command {
                    Start(mode) => self.start_recording(mode.unwrap_or(self.capture_mode)),
                    _ => self.toggle(),
                }
                match (recording, self.recording.is_some()) {
                    (false, true) => "grabando".to_string(),
                    (true, false) => "detenida; procesando la nota".to_string(),
                    (false, false) => "error: no se pudo iniciar la grabación".to_string(),
                    (true, true) => "error: no se pudo detener la grabación".to_string(),
                }
            }
            Status => self.status_json(),
            Show => {
                self.open_window = true;
                "abriendo ventana".to_string()
            }
            // Handled by the caller: it has to stop the event loop.
            Quit => String::new(),
        }
    }

    fn status_json(&self) -> String {
        serde_json::json!({
            "recording": self.recording.is_some(),
            "elapsed_secs": self.recording.as_ref().map(|r| r.session.started_at.elapsed().as_secs()),
            "system_audio": self.recording.as_ref().map(|r| r.used_system),
            "video": self.recording.as_ref().map(|r| r.video),
            "capture_mode": self.capture_mode.word(),
            "queued": self.queued,
            "processing": self.in_progress.as_ref().map(|p| {
                serde_json::json!({ "meeting": p.label, "stage": p.stage.label() })
            }),
            "failed": self.failed.len(),
        })
        .to_string()
    }

    fn toggle(&mut self) {
        if self.recording.is_some() {
            self.stop_recording(StopReason::User);
        } else {
            self.start_recording(self.capture_mode);
        }
    }

    fn set_capture_mode(&mut self, mode: CaptureMode) {
        self.capture_mode = mode;
        self.menu.set_capture_mode(mode);
        if let Err(e) = mode.save() {
            eprintln!("[stt-md] could not save the capture mode: {e:#}");
        }
        println!("[stt-md] capture mode set to {}", mode.word());
    }

    fn start_recording(&mut self, mode: CaptureMode) {
        // Without the model the meeting could be recorded and never become a
        // note; the window shows how far the download is.
        if let Some(name) = self.config().missing_model() {
            println!("[stt-md] not recording: the model {name} is not downloaded yet");
            notifications::model_not_ready();
            self.download_model();
            self.open_window = true;
            return;
        }
        let (mut session, used_system) = match RecordingSession::start_with_fallback() {
            Ok(started) => started,
            Err(e) => {
                eprintln!("[stt-md] failed to start recording: {e:?}");
                notifications::recording_failed(&format!("{e:#}"));
                return;
            }
        };
        sounds::play_start();
        let calendar_title = self.current_event.lock().clone();
        println!(
            "[stt-md] recording started (system audio: {}{})",
            if used_system { "yes" } else { "no — fallback to mic-only" },
            calendar_title
                .as_deref()
                .map(|t| format!("; calendar: {t}"))
                .unwrap_or_default()
        );
        if !used_system {
            notifications::system_audio_unavailable();
        }
        let video = mode.records_video()
            && match session.start_video() {
                Ok(_) => true,
                Err(e) => {
                    eprintln!("[stt-md] screen video unavailable, recording audio only: {e:#}");
                    notifications::video_unavailable(&format!("{e:#}"));
                    false
                }
            };

        // On record from the first second: if the app dies mid-meeting, this
        // file is how the next launch knows there is audio to rescue.
        let (mic_path, sys_path) = session.paths();
        let mut job = Job::for_recording(Local::now(), mic_path, sys_path, calendar_title);
        job.video_path = session.video_path();
        job.video_offset_ms = session.video_offset_ms();
        if let Err(e) = job.save(&self.queue_dir) {
            eprintln!("[stt-md] could not record job {}: {e:#}", job.id);
        }

        *self.state.lock() = AppState::Recording { started_at: session.started_at };
        self.recording = Some(ActiveRecording {
            session,
            job,
            used_system,
            video,
            silence_notified: false,
            remote_missing_notified: false,
        });
        self.redraw();
    }

    fn stop_recording(&mut self, reason: StopReason) {
        let Some(active) = self.recording.take() else {
            return;
        };
        sounds::play_stop();
        *self.state.lock() = AppState::Idle;

        // Wall clock, not Instant: Instant stops while the Mac sleeps,
        // undercounting long meetings. Stopped for silence, the meeting ended
        // when the last voice did, not when the app noticed.
        let ended = match reason {
            StopReason::Silence => {
                Local::now() - chrono::Duration::from_std(active.session.silent_for()).unwrap_or_default()
            }
            _ => Local::now(),
        };
        let mut job = active.job;
        job.duration_min = Some(duration_min(job.started_at, ended));
        job.status = JobStatus::Pending;

        match active.session.stop() {
            Ok(output) => {
                println!(
                    "[stt-md] recording stopped ({reason:?}, {} min, {} tap restarts)",
                    job.duration_min.unwrap_or(0),
                    output.sys_restarts
                );
                // A video that didn't close is not linked; the audio goes on.
                if active.video && output.video_path.is_none() {
                    notifications::video_unavailable("el archivo no se cerró bien");
                }
                job.video_path = output.video_path;
            }
            // Whatever reached the disk before the writer failed is still a
            // recording: let the queue try it instead of dropping the meeting.
            Err(e) => eprintln!("[stt-md] stop error, processing what was written: {e:?}"),
        }
        self.enqueue(job);
        self.redraw();
    }

    fn enqueue(&mut self, job: Job) {
        if let Err(e) = job.save(&self.queue_dir) {
            eprintln!("[stt-md] could not save job {}: {e:#}", job.id);
        }
        if self.job_tx.send(job).is_ok() {
            self.queued += 1;
        }
    }

    fn retry(&mut self, mut job: Job) {
        // A retry asked for by hand starts the crash count over.
        job.attempts = 0;
        self.failed.retain(|j| j.id != job.id);
        self.refresh_failed();
        println!("[stt-md] job {}: retry requested", job.id);
        self.enqueue(job);
        self.redraw();
    }

    /// Picks up what a previous run left in the queue.
    fn resume_queue(&mut self) {
        let recovered = jobs::recover(&self.queue_dir);
        if !recovered.run.is_empty() {
            println!("[stt-md] resuming {} unfinished job(s)", recovered.run.len());
            notifications::recordings_recovered(recovered.run.len());
        }
        for job in recovered.run {
            self.enqueue(job);
        }
        self.failed = recovered.failed;
        self.refresh_failed();
        if let Some(days) = self.config().keep_recordings_days {
            jobs::sweep_old_recordings(&paths::recordings_dir(), &self.queue_dir, days, SystemTime::now());
            self.refresh_recordings_item();
            // The rows say whether their recording is still there.
            self.refresh_recent();
        }
    }

    fn handle_job_event(&mut self, event: JobEvent) {
        match event {
            JobEvent::Started { job } => {
                self.in_progress = Some(InProgress { label: job.label(), job, stage: Stage::Loading });
            }
            JobEvent::Stage { stage, .. } => {
                if let Some(p) = self.in_progress.as_mut() {
                    p.stage = stage;
                }
            }
            JobEvent::Done { meeting, .. } => {
                self.job_finished();
                notifications::meeting_saved(&meeting.title, meeting.duration_min, meeting.model.as_deref());
                if let Some(err) = &meeting.daily_error {
                    notifications::daily_not_updated(err);
                }
                self.refresh_recent();
                self.refresh_spend_item();
            }
            JobEvent::Skipped { reason, .. } => {
                self.job_finished();
                notifications::meeting_skipped(&reason);
            }
            JobEvent::Failed { job, error } => {
                self.job_finished();
                notifications::meeting_failed(&job.label(), &error);
                self.failed.retain(|j| j.id != job.id);
                self.failed.push(job);
                self.refresh_failed();
            }
        }
        self.redraw();
    }

    fn job_finished(&mut self) {
        self.queued = self.queued.saturating_sub(1);
        self.in_progress = None;
        self.refresh_recordings_item();
    }

    /// Everything that can go wrong, or go on too long, while recording.
    fn watch_recording(&mut self) {
        let auto_stop = Duration::from_secs(self.config().auto_stop_silence_min * 60);
        let Some(active) = self.recording.as_mut() else {
            return;
        };

        // A dead system tap is invisible from the outside: the timer keeps
        // running and the WAV keeps growing, only full of zeros. Revive it
        // while the meeting is still happening — afterwards there is nothing
        // to recover. Quietly: most of the time the tap was fine and the
        // other side was simply not talking.
        if active.session.system_audio_stalled() {
            match active.session.restart_system_audio() {
                Ok(n) => println!("[stt-md] system audio silent while something plays; restarted tap ({n})"),
                Err(e) => {
                    eprintln!("[stt-md] could not restart system audio: {e:?}");
                    notifications::system_audio_lost();
                }
            }
        }

        // Nothing is playing and the user keeps talking: the other side is not
        // reaching the output at all, so there is nothing to restart and the
        // only thing that helps is saying so before the meeting ends.
        let missing = active.session.system_audio_missing();
        if missing && !active.remote_missing_notified {
            let mins = recording::SYSTEM_AUDIO_MISSING.as_secs() / 60;
            println!("[stt-md] nothing on the output for {mins} min while the mic hears voice");
            notifications::remote_voice_missing(mins);
        }
        active.remote_missing_notified = missing;

        // Nudge once per quiet stretch; talking again re-arms the reminder.
        let silent_for = active.session.silent_for();
        let quiet = silent_for >= SILENCE_REMINDER;
        if quiet && !active.silence_notified {
            let mins = SILENCE_REMINDER.as_secs() / 60;
            println!("[stt-md] no voice for {mins} min while recording");
            let until_auto_stop = (auto_stop > SILENCE_REMINDER)
                .then(|| (auto_stop - SILENCE_REMINDER).as_secs() / 60);
            notifications::recording_silent(mins, until_auto_stop);
        }
        active.silence_notified = quiet;

        let reason = if !auto_stop.is_zero() && silent_for >= auto_stop {
            Some(StopReason::Silence)
        } else if Local::now() - active.job.started_at >= chrono::Duration::hours(MAX_RECORDING_HOURS) {
            // Safety net for a forgotten Stop: a recording that ran for two
            // days produced a 12 GB WAV that never became a note.
            Some(StopReason::MaxHours)
        } else {
            None
        };
        match reason {
            Some(StopReason::Silence) => {
                let mins = auto_stop.as_secs() / 60;
                println!("[stt-md] no voice for {mins} min; stopping automatically");
                notifications::recording_stopped_for_silence(mins);
            }
            Some(StopReason::MaxHours) => {
                println!("[stt-md] recording hit {MAX_RECORDING_HOURS}h; stopping automatically");
                notifications::recording_auto_stopped(MAX_RECORDING_HOURS);
            }
            _ => {}
        }
        if let Some(reason) = reason {
            self.stop_recording(reason);
        }
    }

    /// An edit to the config file applies to the next meeting without a
    /// relaunch. A file that doesn't parse leaves the previous one in force.
    fn reload_config_if_changed(&mut self) {
        let mtime = config_mtime();
        if mtime == self.cfg_mtime {
            return;
        }
        self.cfg_mtime = mtime;
        match Config::load_or_init().and_then(|cfg| cfg.validate_output().map(|()| cfg)) {
            Ok(cfg) => {
                println!("[stt-md] config reloaded");
                let model_missing = cfg.missing_model().is_some();
                *self.cfg.write() = Arc::new(cfg);
                // Another model named in the file is fetched like the first.
                if model_missing {
                    self.download_model();
                }
                self.refresh_summary_items();
                // The notes folder may be another one now.
                self.reload_library();
            }
            Err(e) => {
                eprintln!("[stt-md] config not reloaded: {e:#}");
                notifications::config_invalid(&format!("{e:#}"));
            }
        }
    }

    fn quit(&mut self) {
        if std::mem::replace(&mut self.has_quit, true) {
            return;
        }
        // A recording in progress is closed and left in the queue: the next
        // launch turns it into its note.
        if let Some(active) = self.recording.take() {
            let mut job = active.job;
            job.duration_min = Some(duration_min(job.started_at, Local::now()));
            job.status = JobStatus::Pending;
            if let Err(e) = active.session.stop() {
                eprintln!("[stt-md] stop error on quit: {e:?}");
            }
            let _ = job.save(&self.queue_dir);
            println!("[stt-md] quitting mid-recording; job {} stays queued", job.id);
        }
        // The job being processed counted an attempt when it began, which is
        // how a meeting that crashes the app every time is caught. Quitting
        // is not a crash: give the attempt back, or three quits during a
        // long summary park a healthy meeting as failed.
        // Only while its file is still there: a job the worker just finished
        // must not come back to life and write its note a second time.
        if let Some(InProgress { job, .. }) = self.in_progress.take()
            && self.queue_dir.join(format!("{}.json", job.id)).exists()
        {
            let mut job = job;
            job.attempts = job.attempts.saturating_sub(1);
            job.status = JobStatus::Pending;
            let _ = job.save(&self.queue_dir);
        }
        if self.queued > 0 {
            println!(
                "[stt-md] quitting with {} job(s) unfinished; they resume on next launch",
                self.queued
            );
        }
        let _ = std::fs::remove_file(paths::socket_path());
        if let Some(window) = self.window.take() {
            window.save_size();
        }
        self.dictation.cancel();
        self.dictation_pill.take();
        self.pill.take();
        self.tray.take();
        logging::drain();
    }

    // --- what the menubar shows ---------------------------------------------

    fn processing_line(&self) -> Option<String> {
        if self.queued == 0 {
            return None;
        }
        let waiting = match self.queued.saturating_sub(1) {
            0 => String::new(),
            n => format!(" (+{n} en cola)"),
        };
        Some(match &self.in_progress {
            Some(p) => format!("Procesando reunión del {}: {}{waiting}", p.label, p.stage.label()),
            None => format!("Procesando{waiting}…"),
        })
    }

    fn redraw(&mut self) {
        self.last_redraw = Instant::now();
        let processing = self.processing_line();
        self.menu.set_capture_enabled(self.recording.is_none());

        let status = match &self.recording {
            Some(active) => {
                let timer = mmss(active.session.started_at.elapsed().as_secs());
                self.menu.toggle.set_text(format!("Detener — {timer}"));
                let source = source_label(active.used_system, active.video);
                let mut status = format!("● Grabando {timer} ({source})");
                if let Some(p) = &processing {
                    status.push_str(&format!(" · {}", p.to_lowercase()));
                }
                status
            }
            None => {
                self.menu.toggle.set_text("Empezar reunión");
                let fetch = self.model_fetch.lock().clone();
                let setup = match fetch {
                    Some(ModelFetch::Downloading(p)) => Some(format!("Descargando el modelo: {}", p.text())),
                    Some(ModelFetch::Failed(_)) => Some("No se pudo descargar el modelo".to_string()),
                    None => None,
                };
                setup.or(processing).unwrap_or_else(|| match &self.hotkey_label {
                    Some(keys) => format!("Listo para grabar · {keys}"),
                    None => "Listo para grabar".to_string(),
                })
            }
        };
        self.menu.status.set_text(&status);

        // Icon only, never a title: text next to it widens the item, and a
        // wide item is the first one a full menubar hides. Swapping the image
        // also keeps the same NSStatusItem — recreating it (the only way to
        // clear a title in tray-icon 0.19) put it at the far left, where it
        // was hidden for good. The timer and the stage live in the menu.
        let recording = self.recording.is_some();
        if let Some(tray) = self.tray.as_ref() {
            if recording != self.recording_icon {
                if let Err(e) = icon::show(tray, recording) {
                    eprintln!("[stt-md] failed to swap the tray icon: {e:?}");
                }
                self.recording_icon = recording;
            }
            let _ = tray.set_tooltip(Some(status));
        }
        if self.window.is_some() || self.pill.is_some() {
            let state = self.page_state();
            if let Some(window) = &self.window {
                window.push(&state);
            }
            if let Some(pill) = &self.pill {
                pill.push(&state);
            }
        }
    }

    /// What the window shows: the same facts as the menu.
    fn page_state(&self) -> PageState {
        let active = self.recording.as_ref();
        let cfg = self.config();
        PageState {
            version: env!("CARGO_PKG_VERSION"),
            recording: active.is_some(),
            timer: mmss(active.map_or(0, |a| a.session.started_at.elapsed().as_secs())),
            source: active
                .map(|a| source_label(a.used_system, a.video).to_string())
                .unwrap_or_default(),
            hotkey: self.hotkey_label.clone(),
            mode: self.capture_mode.word(),
            video_supported: self.video_supported,
            processing: self.processing_line(),
            failed: self.failed.iter().map(PageFailed::from).collect(),
            summary: self.summary_text.clone(),
            spend: self.spend_text.clone(),
            has_key: self.has_key,
            key_provider: self.key_provider.clone(),
            recordings: self.recordings_text.clone(),
            level: active.map_or(0.0, |a| a.session.mic_level()),
            pill: cfg.recording_pill,
            keep_days: cfg.keep_recordings_days,
            notes_dir: cfg.notes_root().display().to_string(),
            dictation: self.page_dictation(&cfg),
            permissions: PagePermissions {
                mic: dictation_os::Permission::Microphone.state().word(),
                accessibility: dictation_os::Permission::Accessibility.state().word(),
                input: dictation_os::Permission::InputMonitoring.state().word(),
            },
            platform: if cfg!(target_os = "macos") { "macos" } else { std::env::consts::OS },
            setup: self.page_setup(&cfg),
            #[cfg(windows)]
            opens_at_login: Some(stt_md::windows::opens_at_login()),
            #[cfg(not(windows))]
            opens_at_login: None,
        }
    }

    fn page_setup(&self, cfg: &Config) -> PageSetup {
        let fetch = self.model_fetch.lock().clone();
        PageSetup {
            downloading: match &fetch {
                Some(ModelFetch::Downloading(p)) => Some(p.text()),
                _ => None,
            },
            percent: match &fetch {
                Some(ModelFetch::Downloading(p)) => p.percent(),
                _ => None,
            },
            failed: match fetch {
                Some(ModelFetch::Failed(e)) => Some(e),
                _ => None,
            },
            model: cfg.missing_model().map(str::to_string),
            needs_key: self.needs_key(),
        }
    }

    /// No key for the model the summaries are asked of. On the Mac a summary
    /// can fall back to Ollama, so a missing key there only matters when
    /// the config names a model that takes one.
    fn needs_key(&self) -> bool {
        !self.has_key
            && !self.key_provider.is_empty()
            && (!cfg!(target_os = "macos") || self.config().llm.is_some())
    }

    /// Fetches the whisper model the config names, on a thread of its own,
    /// unless it is on disk or already on its way.
    fn download_model(&mut self) {
        let cfg = self.config();
        let Some(name) = cfg.missing_model().map(str::to_string) else {
            return;
        };
        {
            let mut fetch = self.model_fetch.lock();
            if matches!(*fetch, Some(ModelFetch::Downloading(_))) {
                return;
            }
            *fetch = Some(ModelFetch::Downloading(model_download::Progress::default()));
        }
        let (state, proxy, dest) = (self.model_fetch.clone(), self.proxy.clone(), cfg.whisper_model_path());
        let spawned = thread::Builder::new().name("model-download".into()).spawn(move || {
            let result = model_download::download(&name, &dest, |progress| {
                *state.lock() = Some(ModelFetch::Downloading(progress));
                let _ = proxy.send_event(());
            });
            match result {
                Ok(()) => {
                    *state.lock() = None;
                    notifications::model_ready();
                }
                Err(e) => {
                    let error = format!("{e:#}");
                    eprintln!("[stt-md] model download failed: {error}");
                    *state.lock() = Some(ModelFetch::Failed(error));
                }
            }
            let _ = proxy.send_event(());
        });
        if let Err(e) = spawned {
            *self.model_fetch.lock() = Some(ModelFetch::Failed(e.to_string()));
        }
        self.last_redraw = Instant::now() - REDRAW;
    }

    /// Sweeps the vault for the iPhone app on another thread, at launch and
    /// every [`VAULT_SYNC`] after, never two at once.
    fn sync_vault_if_due(&mut self) {
        let cfg = self.config();
        if cfg.output_mode != OutputMode::Obsidian
            || self.last_vault_sync.is_some_and(|at| at.elapsed() < VAULT_SYNC)
            || self.vault_syncing.swap(true, Ordering::AcqRel)
        {
            return;
        }
        self.last_vault_sync = Some(Instant::now());
        let busy = self.vault_syncing.clone();
        thread::spawn(move || {
            match vault::phone::sync_vault(&cfg) {
                Ok(report) => {
                    if report.index_written {
                        println!("[stt-md] published {} tags to {}", report.tags, vault::phone::VOCABULARY_INDEX);
                    }
                    for meeting in &report.linked {
                        println!("[stt-md] linked iPhone meeting {} in its daily", meeting.stem);
                    }
                }
                Err(e) => eprintln!("[stt-md] vault sync failed: {e:#}"),
            }
            busy.store(false, Ordering::Release);
        });
    }

    /// Reads OpenRouter's public list of models on another thread, unless
    /// the one in hand is still fresh.
    fn ask_openrouter_models(&mut self) {
        let wait = if self.openrouter_models.is_empty() { MODELS_RETRY } else { MODELS_FRESH };
        if self.openrouter_asked.is_some_and(|at| at.elapsed() < wait) {
            return;
        }
        self.openrouter_asked = Some(Instant::now());
        let (tx, proxy) = (self.llm_tx.clone(), self.proxy.clone());
        thread::spawn(move || {
            let models = models::fetch_openrouter(MODELS_TIMEOUT).map_err(|e| format!("{e:#}"));
            let _ = tx.send(LlmNews::Models(models));
            let _ = proxy.send_event(());
        });
    }

    /// Writes the choice to `[dictation.llm]` in the config file, the same
    /// place a hand edit would go, and takes it up at once.
    fn set_dictation_llm(&mut self, preset: Preset, model: &str) {
        match edit_config(|text| dictation::settings::set_llm(text, &preset.endpoint(model))) {
            Ok(()) => {
                println!("[stt-md] dictation model set to {model} ({})", preset.word());
                self.dictation_test = None;
                self.reload_config_if_changed();
            }
            Err(e) => {
                eprintln!("[stt-md] could not save the dictation model: {e:#}");
                api_key::show_message("stt-md", &format!("No se pudo guardar el modelo en config.toml: {e:#}"));
            }
        }
    }

    fn set_dictation_flag(&mut self, key: &str, on: bool) {
        match edit_config(|text| dictation::settings::set_flag(text, key, on)) {
            Ok(()) => {
                println!("[stt-md] dictation.{key} set to {on}");
                self.reload_config_if_changed();
            }
            Err(e) => {
                eprintln!("[stt-md] could not save dictation.{key}: {e:#}");
                api_key::show_message("stt-md", &format!("No se pudo guardar en config.toml: {e:#}"));
            }
        }
    }

    fn page_dictation_llm(&self, cfg: &Config) -> PageDictationLlm {
        let backend = self.dictation_backend.as_ref();
        let model = backend.map(Backend::model).unwrap_or_default();
        let on_openrouter =
            matches!(backend, Some(Backend::OpenAi { base_url, .. }) if stt_md::llm::openai::takes_reasoning(base_url));
        let preset = match backend {
            Some(Backend::Gemini { .. }) => Some(Preset::Gemini),
            Some(_) if on_openrouter => Some(Preset::OpenRouter),
            _ => None,
        };
        let listed_slow = on_openrouter && models::reasons(&self.openrouter_models, model) == Some(Reasons::Always);
        PageDictationLlm {
            provider: backend.map(Backend::provider_label).unwrap_or_default(),
            model: model.to_string(),
            preset: preset.map(Preset::word),
            own: cfg.dictation.llm.is_some(),
            takes_key: backend.is_some_and(|b| b.key_name().is_some()),
            has_key: self.dictation_has_key,
            slow: listed_slow || stt_md::llm::openai::seen_reasoning(model),
            presets: Preset::ALL
                .into_iter()
                .map(|p| PagePreset {
                    word: p.word(),
                    label: p.label(),
                    model: match p {
                        _ if preset == Some(p) => model.to_string(),
                        Preset::Gemini => stt_md::llm::gemini::DEFAULT_MODEL.to_string(),
                        Preset::OpenRouter => String::new(),
                    },
                })
                .collect(),
            models: models::offered(&self.openrouter_models),
            models_failed: self.openrouter_failed,
            stats: self.dictation_stats.clone(),
            test: self.dictation_test.clone(),
        }
    }

    fn page_dictation(&self, cfg: &Config) -> PageDictation {
        let picked = std::fs::read_to_string(paths::dictation_mode_file()).ok();
        PageDictation {
            enabled: cfg.dictation.enabled,
            key: self.dictation_key,
            mode: cfg.dictation.active_mode(picked.as_deref()).0,
            modes: cfg.dictation.mode_names(),
            vocabulary: cfg.dictation.vocabulary.clone(),
            replacements: cfg.dictation.replacements.len(),
            model: cfg
                .dictation_whisper_model_path()
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default(),
            model_missing: cfg.missing_dictation_model(),
            keep_audio_days: cfg.dictation.keep_audio_days,
            raw_in_pill: cfg.dictation.show_raw_in_pill,
            llm: self.page_dictation_llm(cfg),
        }
    }

    /// Reads the dictation history again for the window, when it is open.
    fn reload_dictations(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        self.dictations = self.dictation.store().load();
        window.dictations(&dictations_json(&self.dictations));
        self.dictation_stats = dictation::history::model_stats(&self.dictations, Local::now(), 7)
            .iter()
            .map(PageModelStat::from)
            .collect();
    }

    fn refresh_summary_items(&mut self) {
        let cfg = self.config();
        let chain = cfg.summary_chain();
        let key_backend = key_backend(&cfg);
        let has_key = key_backend.as_ref().and_then(|b| b.key_name()).is_some_and(|n| api_key::key_for(n).is_some());
        self.key_provider = key_backend.as_ref().map(Backend::provider_label).unwrap_or_default();
        self.summary_text = match (&cfg.llm, chain.first()) {
            // `[llm]`: the model and where it runs, and what backs it up.
            (Some(_), Some(first)) => {
                let backup = chain.get(1).map(|b| format!(" (respaldo: {})", b.model())).unwrap_or_default();
                let missing = first.key_name().is_some_and(|n| api_key::key_for(n).is_none());
                match missing {
                    true => format!("Resumen: {} — falta la API key de {}", first.model(), first.provider_label()),
                    false => format!("Resumen: {} · {}{backup}", first.model(), first.provider_label()),
                }
            }
            (_, Some(Backend::Gemini { model })) if has_key => format!("Resumen: {model} (respaldo local)"),
            (_, Some(Backend::Gemini { model })) => format!("Resumen: local, falta la API key de {model}"),
            _ => format!("Resumen: local ({})", cfg.ollama_model),
        };
        self.has_key = has_key;
        self.dictation_backend = cfg.dictation_chain().into_iter().next();
        self.dictation_has_key = self
            .dictation_backend
            .as_ref()
            .and_then(Backend::key_name)
            .is_some_and(|name| api_key::key_for(name).is_some());
        self.menu.summarizer.set_text(&self.summary_text);
        let provider = if self.key_provider.is_empty() { "Gemini" } else { &self.key_provider };
        self.menu.key.set_text(if has_key {
            format!("Cambiar API key de {provider}…")
        } else {
            format!("Configurar API key de {provider}…")
        });
        self.menu.remove_key.set_text(format!("Quitar API key de {provider}"));
        self.menu.remove_key.set_enabled(has_key);
        self.refresh_spend_item();
    }

    fn refresh_spend_item(&mut self) {
        let today = Local::now().date_naive();
        let t = usage::month_total(today);
        self.spend_text = format!(
            "Gasto Gemini {}: US${} · {} resumen{}",
            usage::month_short_es(today),
            format!("{:.2}", t.cost_usd).replace('.', ","),
            t.calls,
            if t.calls == 1 { "" } else { "es" }
        );
        self.menu.spend.set_text(&self.spend_text);
    }

    fn refresh_recent(&mut self) {
        self.menu.set_recent(&history::recent(RECENT_NOTES));
        self.reload_library();
    }

    /// Reads the window's lists again, off the loop; `tick` picks them up.
    fn reload_library(&mut self) {
        self.library_seq += 1;
        let (seq, tx, proxy, cfg) =
            (self.library_seq, self.library_tx.clone(), self.proxy.clone(), self.config());
        std::thread::spawn(move || {
            let library =
                Library::load(&paths::history_file(), cfg.notes_root(), &paths::recordings_dir());
            let _ = tx.send((seq, library));
            let _ = proxy.send_event(());
        });
    }

    fn refresh_failed(&mut self) {
        if self.menu.set_failed(&self.failed)
            && let Some(tray) = self.tray.as_ref()
        {
            self.menu.apply(tray);
        }
    }

    fn refresh_recordings_item(&mut self) {
        let gb = dir_size(&paths::recordings_dir()) as f64 / 1e9;
        self.recordings_text = format!("{} GB", format!("{gb:.1}").replace('.', ","));
        self.menu
            .recordings
            .set_text(format!("Mostrar grabaciones ({})", self.recordings_text));
        self.reload_library();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn note_paths_survive_the_trip_through_an_obsidian_url() {
        assert_eq!(
            percent_encode("/Users/x/vault/notas/semana-46/reunión de año.md"),
            "%2FUsers%2Fx%2Fvault%2Fnotas%2Fsemana-46%2Freuni%C3%B3n%20de%20a%C3%B1o.md"
        );
    }

    #[test]
    fn timers_grow_an_hour_field_only_when_needed() {
        assert_eq!(mmss(0), "00:00");
        assert_eq!(mmss(754), "12:34");
        assert_eq!(mmss(3_725), "1:02:05");
    }

    #[test]
    fn a_meeting_lasts_at_least_a_minute() {
        let start = Local.with_ymd_and_hms(2026, 11, 10, 17, 0, 0).unwrap();
        assert_eq!(duration_min(start, start + chrono::Duration::seconds(20)), 1);
        assert_eq!(duration_min(start, start + chrono::Duration::minutes(63)), 63);
        // A clock that jumped back must not produce a negative duration.
        assert_eq!(duration_min(start, start - chrono::Duration::minutes(5)), 1);
    }
}
