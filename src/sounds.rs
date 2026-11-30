use std::process::Command;
use std::thread;

const START: &str = "/System/Library/Sounds/Tink.aiff";
const STOP: &str = "/System/Library/Sounds/Pop.aiff";

pub fn play_start() {
    play_async(START);
}

pub fn play_stop() {
    play_async(STOP);
}

fn play_async(path: &'static str) {
    thread::spawn(move || {
        let _ = Command::new("afplay").arg(path).status();
    });
}

/// The sounds of a dictation, played by the app itself. `afplay` is a
/// process to start and an audio device to open before anything is heard,
/// a tenth of a second or more; a sound already in memory starts at once,
/// which is the difference between the key feeling live and feeling late.
#[cfg(target_os = "macos")]
pub mod dictation {
    use std::cell::RefCell;

    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;

    use super::{play_async, START, STOP};

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    thread_local! {
        // `NSSound` belongs to the main thread, where these are called.
        static SOUNDS: RefCell<Vec<(&'static str, Option<Retained<AnyObject>>)>> = const { RefCell::new(Vec::new()) };
    }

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

    fn play(path: &'static str) {
        let played = SOUNDS.with(|sounds| {
            let mut sounds = sounds.borrow_mut();
            if !sounds.iter().any(|(p, _)| *p == path) {
                sounds.push((path, load(path)));
            }
            let sound = sounds.iter().find(|(p, _)| *p == path).and_then(|(_, s)| s.as_ref());
            match sound {
                // SAFETY: plain messages to a live `NSSound`. Stopped first:
                // one still ringing from the last dictation would not start.
                Some(sound) => unsafe {
                    let _: bool = msg_send![&**sound, stop];
                    msg_send![&**sound, play]
                },
                None => false,
            }
        });
        if !played {
            play_async(path);
        }
    }

    /// Reads both sounds into memory, so the first dictation does not.
    pub fn prepare() {
        SOUNDS.with(|sounds| {
            let mut sounds = sounds.borrow_mut();
            for path in [START, STOP] {
                if !sounds.iter().any(|(p, _)| *p == path) {
                    sounds.push((path, load(path)));
                }
            }
        });
    }

    pub fn play_start() {
        play(START);
    }

    pub fn play_stop() {
        play(STOP);
    }
}
