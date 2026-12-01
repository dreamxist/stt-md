pub mod mic;
#[cfg(target_os = "macos")]
pub mod screen_video;
#[cfg(target_os = "macos")]
pub mod system_audio;
#[cfg(not(target_os = "macos"))]
#[path = "system_audio_wasapi.rs"]
pub mod system_audio;
#[cfg(target_os = "macos")]
pub mod video_mux;
pub mod wav_writer;

use anyhow::{anyhow, Result};
use chrono::Local;
use crossbeam_channel::{unbounded, Sender};
use serde::{Deserialize, Serialize};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::paths;
use mic::MicCapture;
#[cfg(target_os = "macos")]
use screen_video::ScreenVideoCapture;
use system_audio::{new_last_audio, LastAudio, SystemAudioCapture, SYSTEM_AUDIO_CHANNELS};

/// The screen recording exists on macOS 15 and later only. Elsewhere a
/// session never has one, and asking for it says so.
#[cfg(not(target_os = "macos"))]
struct ScreenVideoCapture;

#[cfg(not(target_os = "macos"))]
impl ScreenVideoCapture {
    fn start(_path: &std::path::Path) -> Result<Self> {
        Err(anyhow!("grabar la pantalla solo funciona en macOS"))
    }

    fn path(&self) -> &std::path::Path {
        std::path::Path::new("")
    }

    fn stop(self) -> Result<PathBuf> {
        Err(anyhow!("grabar la pantalla solo funciona en macOS"))
    }
}

/// How long the tap may hand us nothing but digital silence *while something is
/// playing* before we call it broken and restart it. With audio on the output
/// there is no innocent explanation, so this can be short.
pub const SYSTEM_AUDIO_STALL: Duration = Duration::from_secs(90);

/// How long the output may stay silent while the mic keeps hearing someone
/// before we tell the user the other side is not arriving.
///
/// This is the case that cost a 31-minute meeting: an incoming phone call took
/// the output away and the remote side stopped reaching the speaker at 14:41 —
/// which is why the mic never picked it up either. Restarting the tap would
/// have captured nothing, because there was nothing playing to capture; only a
/// warning while the meeting was still running could have saved it. Eight
/// minutes because a meeting where the other side says nothing for that long is
/// rarer than one that has quietly broken: a real recording went 4,5 minutes.
pub const SYSTEM_AUDIO_MISSING: Duration = Duration::from_secs(8 * 60);

/// When to restart a tap that delivers nothing but zeros while audio plays.
///
/// Zeros with something playing is what a dead tap looks like, but it is also
/// what a call looks like while the user presents for two minutes and nobody
/// else speaks: the browser keeps its output open and sends exact silence. A
/// fixed budget of five restarts was spent on one such meeting, each with its
/// own alarming notification, leaving nothing for a tap that really died
/// later. So a restart that is followed by audio proves nothing was wrong and
/// costs nothing, and one that isn't doubles the wait before the next try:
/// 90 s, 3 min, 6 min, up to 24 min — a handful per hour at worst, never zero.
#[derive(Debug, Default)]
struct RestartBackoff {
    /// Restarts in a row that were not followed by any audio.
    fruitless: u32,
    restarted_at: Option<Instant>,
}

impl RestartBackoff {
    fn wait(&self) -> Duration {
        SYSTEM_AUDIO_STALL * 2u32.pow(self.fruitless.min(4))
    }

    /// Whether a restart is due, given when the tap last delivered audio.
    fn due(&mut self, last_audio: Instant, now: Instant) -> bool {
        if self.restarted_at.is_some_and(|r| last_audio > r) {
            *self = Self::default();
        }
        now.saturating_duration_since(last_audio) >= self.wait()
    }

    fn restarted(&mut self, now: Instant) {
        self.fruitless += 1;
        self.restarted_at = Some(now);
    }
}
use wav_writer::{LastVoice, Level, WavSink};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioSource {
    #[default]
    MicOnly,
    MicAndSystem,
}

/// What a recording captures. Audio alone is the default and behaves exactly
/// as before; audio + video also records the main display to an HEVC mp4.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    #[default]
    Audio,
    AudioVideo,
}

impl CaptureMode {
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim() {
            "audio" => Some(Self::Audio),
            "audio_video" | "video" => Some(Self::AudioVideo),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Audio => "audio",
            Self::AudioVideo => "audio_video",
        }
    }

    pub fn records_video(self) -> bool {
        self == Self::AudioVideo
    }

    /// The mode picked from the menu, kept across launches. Lives in its own
    /// file because rewriting `config.toml` would drop the user's comments.
    pub fn load() -> Self {
        std::fs::read_to_string(paths::capture_mode_file())
            .ok()
            .and_then(|s| Self::parse(&s))
            .unwrap_or_default()
    }

    pub fn save(self) -> Result<()> {
        std::fs::write(paths::capture_mode_file(), self.word())?;
        Ok(())
    }
}

/// SCRecordingOutput, which writes the mp4, exists from macOS 15 on.
#[cfg(target_os = "macos")]
pub fn video_supported() -> bool {
    macos_major_version().is_some_and(|v| v >= 15)
}

#[cfg(not(target_os = "macos"))]
pub fn video_supported() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn macos_major_version() -> Option<u32> {
    let mut buf = [0u8; 32];
    let mut len = buf.len();
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.osproductversion".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    let version = std::str::from_utf8(&buf[..len]).ok()?.trim_end_matches('\0');
    version.split('.').next()?.parse().ok()
}

/// Paths of the WAV file(s) produced by a recording session. `sys_path` is
/// present only when system audio was captured (mic+system mode).
#[derive(Debug, Clone)]
pub struct RecordingOutput {
    pub mic_path: PathBuf,
    pub sys_path: Option<PathBuf>,
    /// Times the system tap died and had to be revived mid-recording.
    pub sys_restarts: u32,
    /// The screen recording, when the session had one and it closed cleanly.
    pub video_path: Option<PathBuf>,
}

/// The system-audio tap and everything needed to revive it.
///
/// The spare sender lives here on purpose: dropping the tap has to drop it
/// too, or the WAV writer keeps waiting on a channel nobody will close and
/// `stop()` hangs joining it. Keeping them in one owner is what makes that
/// mistake impossible rather than merely documented.
struct SystemTap {
    capture: Option<SystemAudioCapture>,
    tx: Sender<Vec<f32>>,
    /// The rate the track is written at, kept for the silence a restart
    /// writes. The tap opened again on the same output keeps it.
    sample_rate: u32,
    last_audio: LastAudio,
    restarts: u32,
    backoff: RestartBackoff,
}

pub struct RecordingSession {
    pub started_at: Instant,
    pub source: AudioSource,
    mic: MicCapture,
    system: Option<SystemTap>,
    mic_wav: WavSink,
    sys_wav: Option<WavSink>,
    last_voice: LastVoice,
    mic_level: Level,
    video: Option<ScreenVideoCapture>,
    /// How far into the audio the video started; the soundtrack added to the
    /// mp4 skips that much so image and sound line up.
    video_offset: Duration,
}

impl RecordingSession {
    pub fn start(source: AudioSource) -> Result<Self> {
        match source {
            AudioSource::MicOnly => Self::start_mic_only(),
            AudioSource::MicAndSystem => Self::start_mic_and_system(),
        }
    }

    /// Tries mic + system audio first; if SCStream fails (no Screen Recording
    /// permission, macOS <13, or other SCK error) falls back to mic-only and
    /// returns `(session, false)`. On success returns `(session, true)`.
    pub fn start_with_fallback() -> Result<(Self, bool)> {
        match Self::start_mic_and_system() {
            Ok(s) => Ok((s, true)),
            Err(e) => {
                eprintln!("[stt-md] system audio capture failed ({e:?}); falling back to mic-only");
                Self::start_mic_only().map(|s| (s, false))
            }
        }
    }

    fn start_mic_only() -> Result<Self> {
        let (tx, rx) = unbounded::<Vec<f32>>();
        let mic = MicCapture::start(tx)?;
        let path = paths::recordings_dir().join(format!("{}.wav", timestamp_base()));
        let last_voice: LastVoice = Arc::new(Mutex::new(Instant::now()));
        let mic_level = Level::default();
        let mic_wav = WavSink::spawn_metered(
            rx,
            mic.sample_rate,
            mic.channels,
            path,
            last_voice.clone(),
            mic_level.clone(),
        )?;
        Ok(Self {
            started_at: Instant::now(),
            source: AudioSource::MicOnly,
            mic,
            system: None,
            mic_wav,
            sys_wav: None,
            last_voice,
            mic_level,
            video: None,
            video_offset: Duration::ZERO,
        })
    }

    /// Mic and system audio are written to two separate WAVs (`<ts>-mic.wav`
    /// and `<ts>-sys.wav`), each in its capture's native format. Keeping the
    /// tracks apart avoids clipping from additive mixing and lets the
    /// transcription step label who spoke (local user vs. remote side).
    fn start_mic_and_system() -> Result<Self> {
        let (mic_tx, mic_rx) = unbounded::<Vec<f32>>();
        let (sys_tx, sys_rx) = unbounded::<Vec<f32>>();

        let mic = MicCapture::start(mic_tx)?;
        let sys_last_audio = new_last_audio();
        let capture = SystemAudioCapture::start(sys_tx.clone(), sys_last_audio.clone())?;
        let sys_rate = capture.sample_rate;
        let system = SystemTap {
            capture: Some(capture),
            tx: sys_tx,
            sample_rate: sys_rate,
            last_audio: sys_last_audio,
            restarts: 0,
            backoff: RestartBackoff::default(),
        };

        let base = timestamp_base();
        let mic_path = paths::recordings_dir().join(format!("{base}-mic.wav"));
        let sys_path = paths::recordings_dir().join(format!("{base}-sys.wav"));

        let last_voice: LastVoice = Arc::new(Mutex::new(Instant::now()));
        let mic_level = Level::default();
        let mic_wav = WavSink::spawn_metered(
            mic_rx,
            mic.sample_rate,
            mic.channels,
            mic_path,
            last_voice.clone(),
            mic_level.clone(),
        )?;
        let sys_wav = WavSink::spawn(
            sys_rx,
            sys_rate,
            SYSTEM_AUDIO_CHANNELS,
            sys_path,
            last_voice.clone(),
        )?;

        Ok(Self {
            started_at: Instant::now(),
            source: AudioSource::MicAndSystem,
            mic,
            system: Some(system),
            mic_wav,
            sys_wav: Some(sys_wav),
            last_voice,
            mic_level,
            video: None,
            video_offset: Duration::ZERO,
        })
    }

    /// The WAV(s) this session is writing, known from the first sample so the
    /// recording can be put on record before it ends.
    pub fn paths(&self) -> (PathBuf, Option<PathBuf>) {
        (
            self.mic_wav.path.clone(),
            self.sys_wav.as_ref().map(|w| w.path.clone()),
        )
    }

    /// Starts recording the screen next to the audio, named after the same
    /// timestamp (`<ts>.mp4`). The audio is already running, so a failure here
    /// leaves an audio-only recording rather than no recording.
    pub fn start_video(&mut self) -> Result<PathBuf> {
        let stem = self
            .mic_wav
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().trim_end_matches("-mic").to_string())
            .unwrap_or_else(timestamp_base);
        let path = paths::recordings_dir().join(format!("{stem}.mp4"));
        let capture = ScreenVideoCapture::start(&path)?;
        self.video_offset = self.started_at.elapsed();
        self.video = Some(capture);
        Ok(path)
    }

    pub fn video_path(&self) -> Option<PathBuf> {
        self.video.as_ref().map(|v| v.path().to_path_buf())
    }

    pub fn video_offset_ms(&self) -> u64 {
        self.video_offset.as_millis() as u64
    }

    /// How loud the microphone is right now (RMS, 0 to 1), for a meter.
    pub fn mic_level(&self) -> f32 {
        self.mic_level.get()
    }

    /// How long neither the mic nor the system audio has carried voice.
    pub fn silent_for(&self) -> Duration {
        self.last_voice.lock().elapsed()
    }

    /// Whether the tap looks broken: exact zeros while an app is actually playing.
    ///
    /// The mic is no help in deciding this. Both a dead tap and an ordinary
    /// quiet stretch deliver exact zeros — a real 37-minute recording held 268
    /// seconds of them with the tap perfectly alive — so keying off "the mic
    /// hears someone" restarts a healthy stream. Asking the HAL who is playing
    /// separates most cases, and [`RestartBackoff`] absorbs the rest.
    pub fn system_audio_stalled(&mut self) -> bool {
        let Some(tap) = self.system.as_mut() else {
            return false;
        };
        let last_audio = *tap.last_audio.lock();
        tap.backoff.due(last_audio, Instant::now())
            && crate::meeting_detector::output_is_playing()
    }

    /// Whether the other side has stopped arriving: nothing has played for a
    /// long while, yet the mic keeps hearing someone talk. Nothing to restart
    /// here — the audio is not reaching the output at all — so the only useful
    /// move is telling the user while the meeting can still be saved.
    pub fn system_audio_missing(&self) -> bool {
        let Some(tap) = self.system.as_ref() else {
            return false;
        };
        tap.last_audio.lock().elapsed() >= SYSTEM_AUDIO_MISSING
            && self.silent_for() < Duration::from_secs(60)
    }

    /// Tears the SCStream down and opens a new one onto the same channel, so
    /// the WAV writer keeps appending to the file it already has. The time the
    /// handover takes is written as silence, which keeps everything after it
    /// lined up with the mic track.
    pub fn restart_system_audio(&mut self) -> Result<u32> {
        let Some(tap) = self.system.as_mut() else {
            return Err(anyhow!("esta sesión no está capturando audio del sistema"));
        };
        let started = Instant::now();
        tap.restarts += 1;
        tap.backoff.restarted(started);
        // Drop first: two taps on the same display fight over the audio unit.
        tap.capture = None;
        *tap.last_audio.lock() = started;
        tap.capture = Some(SystemAudioCapture::start(
            tap.tx.clone(),
            tap.last_audio.clone(),
        )?);
        let gap = (started.elapsed().as_secs_f64() * tap.sample_rate as f64) as usize
            * SYSTEM_AUDIO_CHANNELS as usize;
        let _ = tap.tx.send(vec![0.0; gap]);
        Ok(tap.restarts)
    }

    /// How many times the tap had to be revived. Surfaces in the note so a
    /// transcript stitched across a dropout is never read as a clean one.
    pub fn system_restarts(&self) -> u32 {
        self.system.as_ref().map_or(0, |t| t.restarts)
    }

    pub fn stop(mut self) -> Result<RecordingOutput> {
        let sys_restarts = self.system_restarts();
        let video_path = self.video.take().and_then(|v| {
            v.stop()
                .map_err(|e| eprintln!("[stt-md] screen video lost: {e:#}"))
                .ok()
        });
        let output = RecordingOutput {
            mic_path: self.mic_wav.path.clone(),
            sys_path: self.sys_wav.as_ref().map(|w| w.path.clone()),
            sys_restarts,
            video_path,
        };

        // Drop the captures first so every sender closes; each WAV writer then
        // sees Disconnected, drains and finalizes its file. `SystemTap` owns
        // the spare sender the watchdog needs, so letting it go releases both.
        drop(self.mic);
        drop(self.system);

        self.mic_wav
            .handle
            .join()
            .map_err(|_| anyhow!("mic wav writer thread panicked"))??;
        if let Some(sys_wav) = self.sys_wav {
            join_or_log("sys wav writer", sys_wav.handle);
        }
        Ok(output)
    }
}

fn timestamp_base() -> String {
    Local::now().format("%Y-%m-%d-%H%M%S").to_string()
}

fn join_or_log(name: &str, handle: JoinHandle<Result<()>>) {
    match handle.join() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => eprintln!("[stt-md] {name} error: {e:?}"),
        Err(_) => eprintln!("[stt-md] {name} thread panicked"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_modes_read_back_what_they_write() {
        for mode in [CaptureMode::Audio, CaptureMode::AudioVideo] {
            assert_eq!(CaptureMode::parse(mode.word()), Some(mode));
        }
        assert_eq!(CaptureMode::parse("video\n"), Some(CaptureMode::AudioVideo));
        assert_eq!(CaptureMode::parse("pantalla"), None);
        assert_eq!(CaptureMode::default(), CaptureMode::Audio);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn this_mac_reports_a_macos_version() {
        assert!(macos_major_version().is_some_and(|v| v >= 11));
    }

    #[test]
    fn restarts_back_off_until_audio_proves_the_tap_alive() {
        let t0 = Instant::now();
        let secs = |s: u64| t0 + Duration::from_secs(s);
        let mut b = RestartBackoff::default();

        // Silent since t0: nothing before 90 s, a restart at 90 s.
        assert!(!b.due(t0, secs(60)));
        assert!(b.due(t0, secs(90)));
        b.restarted(secs(90));

        // Still silent after the restart (which resets the clock to 90 s):
        // the second try waits 3 minutes, the third 6.
        assert!(!b.due(secs(90), secs(90 + 100)));
        assert!(b.due(secs(90), secs(90 + 180)));
        b.restarted(secs(270));
        assert!(!b.due(secs(270), secs(270 + 300)));
        assert!(b.due(secs(270), secs(270 + 360)));
        b.restarted(secs(630));

        // Audio arrives: whatever happened, the tap works. Back to 90 s.
        let heard = secs(700);
        assert!(!b.due(heard, secs(760)));
        assert_eq!(b.fruitless, 0);
        assert!(b.due(heard, secs(790)));
    }

    #[test]
    fn the_wait_stops_growing_but_restarts_never_stop() {
        let mut b = RestartBackoff::default();
        let t0 = Instant::now();
        for _ in 0..50 {
            b.restarted(t0);
        }
        assert_eq!(b.wait(), SYSTEM_AUDIO_STALL * 16);
    }
}
