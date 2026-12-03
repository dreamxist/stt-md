use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::Mutex;

/// A notification waiting for the main thread.
pub struct Pending {
    summary: String,
    body: String,
}

struct MainThread {
    tx: Sender<Pending>,
    wake: Box<dyn Fn() + Send>,
}

static MAIN_THREAD: Mutex<Option<MainThread>> = Mutex::new(None);

/// On macOS 26, showing a notification from a worker thread leaves the tray
/// icon visible but its menu never opens again for the life of the process.
/// Once this is called, every notification is queued and woken over to the
/// main loop, which shows it with `show_pending`. The CLIs never call it and
/// keep showing notifications where they are raised.
pub fn route_to_main_thread(wake: impl Fn() + Send + 'static) -> Receiver<Pending> {
    let (tx, rx) = unbounded();
    *MAIN_THREAD.lock() = Some(MainThread { tx, wake: Box::new(wake) });
    rx
}

/// Main thread only.
pub fn show_pending(rx: &Receiver<Pending>) {
    while let Ok(pending) = rx.try_recv() {
        show(&pending.summary, &pending.body);
    }
}

fn notify(summary: &str, body: &str) {
    if let Some(main) = MAIN_THREAD.lock().as_ref() {
        let pending = Pending { summary: summary.to_string(), body: body.to_string() };
        if main.tx.send(pending).is_ok() {
            (main.wake)();
            return;
        }
    }
    show(summary, body);
}

fn show(summary: &str, body: &str) {
    let _ = notify_rust::Notification::new()
        .summary(summary)
        .body(body)
        .appname("stt-md")
        .show();
}

/// How to start a recording, as the reminders phrase it. Set once at launch,
/// when it is known whether the global shortcut could be registered.
static START_HINT: Mutex<String> = Mutex::new(String::new());

pub fn set_start_hint(hint: String) {
    *START_HINT.lock() = hint;
}

fn start_hint() -> String {
    let hint = START_HINT.lock();
    if hint.is_empty() {
        if cfg!(target_os = "macos") {
            "Click en STT en la menubar → Empezar reunión.".to_string()
        } else {
            "Click en el ícono de stt-md en la bandeja → Empezar reunión.".to_string()
        }
    } else {
        hint.clone()
    }
}

pub fn meeting_saved(title: &str, duration_min: i64, model: Option<&str>) {
    let body = match model {
        Some(model) => format!("{title} · {duration_min} min · resumen de {model}"),
        None => format!("{title} · {duration_min} min · sin resumen: la nota trae la transcripción"),
    };
    notify("Reunión guardada", &body);
}

/// The note is fine but its link did not make it into the daily.
pub fn daily_not_updated(err: &str) {
    notify("La nota se guardó, pero no se pudo enlazar en el daily", err);
}

pub fn vault_not_pushed(err: &str) {
    notify("La nota se guardó, pero no se subió al repositorio del vault", err);
}

pub fn meeting_skipped(reason: &str) {
    notify("No se creó nota", &format!("No había nada que transcribir: {reason}"));
}

pub fn meeting_failed(label: &str, err: &str) {
    notify(
        &format!("No se pudo procesar la reunión del {label}"),
        &format!("{err}. El audio está a salvo: reintenta desde el menú STT."),
    );
}

pub fn recording_failed(err: &str) {
    notify("No se pudo iniciar la grabación", err);
}

/// Recordings left unfinished by a crash or a forced quit, picked up at launch.
pub fn recordings_recovered(count: usize) {
    let body = if count == 1 {
        "Quedó una reunión sin procesar de la última vez; se está procesando ahora.".to_string()
    } else {
        format!("Quedaron {count} reuniones sin procesar de la última vez; se están procesando ahora.")
    };
    notify("Recuperando grabaciones", &body);
}

pub fn config_invalid(err: &str) {
    notify(
        "La configuración tiene un error",
        &format!("Se sigue usando la anterior. {err}"),
    );
}

/// The calendar and the mic detector usually both see the same meeting a few
/// minutes apart (event starts, then you join the call). One nudge is enough.
const START_REMINDER_DEDUP: Duration = Duration::from_secs(10 * 60);
static LAST_START_REMINDER: Mutex<Option<Instant>> = Mutex::new(None);

fn start_reminder(summary: &str, body: &str) {
    let mut last = LAST_START_REMINDER.lock();
    if last.is_some_and(|t| t.elapsed() < START_REMINDER_DEDUP) {
        return;
    }
    *last = Some(Instant::now());
    notify(summary, body);
}

pub fn meeting_detected(app_name: &str) {
    start_reminder(
        "¿Reunión en curso?",
        &format!("{app_name} está usando el micrófono. {}", start_hint()),
    );
}

pub fn calendar_meeting_starting(title: &str) {
    start_reminder(
        "¿Grabo la reunión?",
        &format!("«{title}» empieza ahora. {}", start_hint()),
    );
}

pub fn meeting_ended_still_recording() {
    notify(
        "¿Terminó la reunión?",
        "La app de la reunión soltó el micrófono y stt-md sigue grabando. Click en STT → Detener.",
    );
}

pub fn recording_auto_stopped(hours: i64) {
    notify(
        "Grabación detenida automáticamente",
        &format!("Llevaba {hours} h grabando; se detuvo y se está procesando."),
    );
}

pub fn recording_stopped_for_silence(minutes: u64) {
    notify(
        "Grabación detenida por silencio",
        &format!("Pasaron {minutes} min sin voz, así que se detuvo sola y la nota ya se está procesando. Si la reunión sigue, vuelve a grabar."),
    );
}

pub fn system_audio_unavailable() {
    notify(
        "Grabando solo el micrófono",
        if cfg!(target_os = "macos") {
            "No se pudo capturar el audio del sistema: revisa el permiso de Grabación de pantalla para stt-md en Ajustes del Sistema → Privacidad."
        } else {
            "No se pudo capturar el audio del sistema: revisa que haya una salida de audio activa (parlantes o audífonos) y vuelve a grabar."
        },
    );
}

pub fn model_ready() {
    notify("stt-md está listo", &format!("El modelo de transcripción ya se descargó. {}", start_hint()));
}

pub fn model_not_ready() {
    notify(
        "Todavía no se puede grabar",
        "Falta terminar de descargar el modelo de transcripción; la ventana de stt-md muestra cuánto queda.",
    );
}

pub fn video_unavailable(reason: &str) {
    notify(
        "Grabando sin video",
        &format!("No se pudo grabar la pantalla ({reason}). El audio se graba igual."),
    );
}

pub fn recording_silent(minutes: u64, auto_stop_in: Option<u64>) {
    let tail = match auto_stop_in {
        Some(more) => format!("Si sigue así se detiene sola en {more} min."),
        None => "Click en STT → Detener.".to_string(),
    };
    notify(
        "¿Terminó la reunión?",
        &format!("Llevas {minutes} min sin voz y stt-md sigue grabando. {tail}"),
    );
}

pub fn system_audio_lost() {
    notify(
        "Se perdió el audio del sistema",
        "No se pudo recuperar la captura: desde aquí solo queda tu micrófono. Detén y vuelve a grabar si necesitas la otra voz.",
    );
}

pub fn remote_voice_missing(minutes: u64) {
    notify(
        "No está llegando la otra voz",
        &format!(
            "Llevas {minutes} min hablando sin que suene nada por el parlante. Revisa el audio de la reunión: lo que digan los demás no se está grabando."
        ),
    );
}

pub fn dictation_on_pasteboard() {
    notify(
        "Dictado listo en el portapapeles",
        "Falta el permiso de Accesibilidad para pegarlo solo. Pégalo con ⌘V; también quedó en el historial de Dictado.",
    );
}

pub fn dictation_failed(err: &str) {
    notify(
        "No se pudo transcribir el dictado",
        &format!("El audio quedó guardado en el historial de Dictado. {err}"),
    );
}

pub fn dictation_unavailable(err: &str) {
    notify("No se pudo empezar el dictado", err);
}

pub fn dictation_raw(reason: &str) {
    notify(
        "Dictado pegado sin pulir",
        &format!("El modelo no respondió, así que se pegó la transcripción tal cual. {reason}"),
    );
}

pub fn dictation_copied(app: &str) {
    let body = if app.is_empty() {
        "No se sabe en qué app se dictó. Quedó en el portapapeles: pégalo con ⌘V.".to_string()
    } else {
        format!("{app} ya no está abierta. Quedó en el portapapeles: pégalo con ⌘V.")
    };
    notify("Dictado copiado", &body);
}
