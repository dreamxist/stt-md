//! What only macOS has, as the rest of the app sees it elsewhere: the meeting
//! reminders read the calendar and the audio HAL, so on other systems they
//! are simply never there.

pub mod meeting_detector {
    use std::sync::Arc;

    use parking_lot::Mutex;

    use crate::app_state::AppState;

    pub fn spawn(_state: Arc<Mutex<AppState>>, _custom_apps: Option<Vec<String>>) {}

    /// Unknown here, so a silent system track is never taken for a dead one.
    pub fn output_is_playing() -> bool {
        false
    }
}

pub mod calendar_reminder {
    use std::sync::Arc;

    use parking_lot::Mutex;

    use crate::app_state::AppState;

    pub type CurrentEvent = Arc<Mutex<Option<String>>>;

    pub fn spawn(_state: Arc<Mutex<AppState>>, _current: CurrentEvent) {}
}
