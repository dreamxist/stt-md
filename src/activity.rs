//! Telling the system the app is busy.
//!
//! A menubar app with no window is the first thing App Nap puts to sleep: its
//! timers stretch to several seconds and its threads lose priority. That is
//! fine while idle and wrong while a meeting is being recorded or transcribed,
//! so those stretches are declared as user-initiated activity, which also
//! keeps the Mac from idle-sleeping in the middle of them. On Windows the
//! same stretches keep the PC from sleeping.

#[cfg(target_os = "macos")]
pub use macos::KeepAwake;
#[cfg(windows)]
pub use windows::KeepAwake;
#[cfg(not(any(target_os = "macos", windows)))]
pub use other::KeepAwake;

#[cfg(target_os = "macos")]
mod macos {
    use objc2::rc::Retained;
    use objc2::runtime::{NSObjectProtocol, ProtocolObject};
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

    /// Held for as long as the work lasts; dropping it ends the activity.
    pub struct KeepAwake {
        token: Retained<ProtocolObject<dyn NSObjectProtocol>>,
    }

    impl KeepAwake {
        pub fn begin(reason: &str) -> Self {
            let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiated,
                &NSString::from_str(reason),
            );
            Self { token }
        }
    }

    impl KeepAwake {
        /// For a dictation: the floating recorder is redrawn many times a
        /// second from this app's timers, which App Nap would stretch to
        /// seconds while another app is in front. Unlike [`KeepAwake::begin`]
        /// this does not hold the Mac awake; a dictation is over in seconds.
        pub fn responsive(reason: &str) -> Self {
            let token = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep | NSActivityOptions::LatencyCritical,
                &NSString::from_str(reason),
            );
            Self { token }
        }
    }

    impl Drop for KeepAwake {
        fn drop(&mut self) {
            // SAFETY: `token` is what `beginActivityWithOptions:reason:` returned.
            unsafe { NSProcessInfo::processInfo().endActivity(&self.token) };
        }
    }
}

#[cfg(windows)]
mod windows {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};

    /// How many holds are alive. The execution state belongs to the thread
    /// that set it, and every hold is taken and let go on the event loop's.
    static HELD: AtomicUsize = AtomicUsize::new(0);

    /// Held for as long as the work lasts; dropping it lets the PC sleep
    /// again. The screen may still turn off: only the system is kept up.
    pub struct KeepAwake {
        /// Whether this one counts: a dictation's never holds the PC.
        counted: bool,
    }

    impl KeepAwake {
        pub fn begin(_reason: &str) -> Self {
            if HELD.fetch_add(1, Ordering::SeqCst) == 0 {
                // SAFETY: plain flags.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
            }
            Self { counted: true }
        }

        pub fn responsive(_reason: &str) -> Self {
            Self { counted: false }
        }
    }

    impl Drop for KeepAwake {
        fn drop(&mut self) {
            if self.counted && HELD.fetch_sub(1, Ordering::SeqCst) == 1 {
                // SAFETY: plain flags; ES_CONTINUOUS alone clears the hold.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod other {
    pub struct KeepAwake;

    impl KeepAwake {
        pub fn begin(_reason: &str) -> Self {
            Self
        }

        pub fn responsive(_reason: &str) -> Self {
            Self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_activity_begins_and_ends_without_complaint() {
        let first = KeepAwake::begin("test");
        let second = KeepAwake::begin("test, nested");
        drop(first);
        drop(second);
        drop(KeepAwake::responsive("test, dictation"));
    }
}
