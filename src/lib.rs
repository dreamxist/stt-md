pub mod activity;
pub mod api_key;
pub mod app_state;
pub mod audio_utils;
#[cfg(target_os = "macos")]
pub mod calendar_reminder;
pub mod config;
pub mod control;
pub mod dictation;
pub mod history;
pub mod jobs;
pub mod library;
pub mod llm;
pub mod logging;
#[cfg(target_os = "macos")]
pub mod meeting_detector;
pub mod model_download;
pub mod notifications;
pub mod paths;
pub mod pipeline;
pub mod recording;
pub mod sounds;
pub mod transcription;
pub mod usage;
pub mod vault;
#[cfg(windows)]
pub mod windows;

#[cfg(not(target_os = "macos"))]
mod unsupported;
#[cfg(not(target_os = "macos"))]
pub use unsupported::{calendar_reminder, meeting_detector};
