//! The start and stop sounds. macOS only: elsewhere the app records in
//! silence, and the tray icon is what says it is recording.

#[cfg(target_os = "macos")]
use std::process::Command;
#[cfg(target_os = "macos")]
use std::thread;

#[cfg(target_os = "macos")]
const START: &str = "/System/Library/Sounds/Tink.aiff";
#[cfg(target_os = "macos")]
const STOP: &str = "/System/Library/Sounds/Pop.aiff";

pub fn play_start() {
    #[cfg(target_os = "macos")]
    play_async(START);
}

pub fn play_stop() {
    #[cfg(target_os = "macos")]
    play_async(STOP);
}

#[cfg(target_os = "macos")]
fn play_async(path: &'static str) {
    thread::spawn(move || {
        let _ = Command::new("afplay").arg(path).status();
    });
}

/// The sounds of a dictation, played by the app itself, already in
/// memory: `afplay` is a process to start before anything is heard.
///
/// On a thread of their own: starting a sound can take a fifth of a second
/// when the audio output has gone to sleep, and on the main thread that is
/// a fifth of a second before the microphone is opened.
#[cfg(target_os = "macos")]
pub mod dictation {
    use std::sync::mpsc::{channel, Sender};
    use std::sync::OnceLock;
    use std::time::Instant;

    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    use super::{play_async, START, STOP};

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    /// A sound to play, and since when it has been wanted, for the log.
    type Wanted = (&'static str, Option<Instant>);

    static PLAYER: OnceLock<Sender<Wanted>> = OnceLock::new();

    fn load(path: &str) -> Option<Retained<AnyObject>> {
        // SAFETY: `alloc` and `initWithContentsOfFile:byReference:` are the
        // documented way to make an `NSSound`; `init` returns nil, which
        // `from_raw` turns into `None`, when the file cannot be read.
        unsafe {
            let sound: *mut AnyObject = msg_send![class!(NSSound), alloc];
            let sound: *mut AnyObject =
                msg_send![sound, initWithContentsOfFile: &*NSString::from_str(path), byReference: true];
            Retained::from_raw(sound)
        }
    }

    fn player() -> &'static Sender<Wanted> {
        PLAYER.get_or_init(|| {
            let (tx, rx) = channel::<Wanted>();
            std::thread::spawn(move || {
                // Made and used on this thread only.
                let sounds = [(START, load(START)), (STOP, load(STOP))];
                while let Ok((path, since)) = rx.recv() {
                    let sound = sounds.iter().find(|(p, _)| *p == path).and_then(|(_, s)| s.as_ref());
                    // A pool per sound: this thread has none of its own, and
                    // what AppKit autoreleases here would pile up for good.
                    let played = objc2::rc::autoreleasepool(|_| match sound {
                        // SAFETY: plain messages to a live `NSSound`. Stopped
                        // first: one still ringing would not start again.
                        Some(sound) => unsafe {
                            let _: bool = msg_send![&**sound, stop];
                            msg_send![&**sound, play]
                        },
                        None => false,
                    });
                    if !played {
                        play_async(path);
                    }
                    if let Some(since) = since {
                        println!("[stt-md] dictation sound: key_to_sound={}ms", since.elapsed().as_millis());
                    }
                }
            });
            tx
        })
    }

    /// Starts the thread and reads both sounds into memory, so the first
    /// dictation does not.
    pub fn prepare() {
        player();
    }

    /// `key_at` is when the dictation key went down.
    pub fn play_start(key_at: Instant) {
        let _ = player().send((START, Some(key_at)));
    }

    pub fn play_stop() {
        let _ = player().send((STOP, None));
    }
}

#[cfg(not(target_os = "macos"))]
pub mod dictation {
    use std::time::Instant;

    pub fn prepare() {}

    pub fn play_start(_key_at: Instant) {}

    pub fn play_stop() {}
}
