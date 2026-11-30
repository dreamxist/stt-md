//! System-wide dictation: hold or tap a key, talk, and the text lands in
//! whatever app is in front.
//!
//! Apart from meetings on purpose. A dictation is microphone only, never
//! becomes a note, and has to be back within a couple of seconds, so it has
//! its own capture, its own whisper model kept in memory, and its own
//! history in the app's data folder.

pub mod chunker;
pub mod clipboard;
pub mod history;
pub mod hotkey;
pub mod import;
pub mod meter;
pub mod prompt;
pub mod replacements;
pub mod settings;

// The parts above are plain logic and build anywhere; these talk to macOS.
#[cfg(target_os = "macos")]
pub mod controller;
#[cfg(target_os = "macos")]
pub mod engine;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "macos")]
pub mod polish;
#[cfg(target_os = "macos")]
pub mod session;
