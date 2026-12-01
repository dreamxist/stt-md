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

pub mod controller;
pub mod engine;
pub mod polish;
pub mod session;

// What dictation asks of the system: the key, the pasteboard, the paste
// and the app in front. Dictation is macOS only for now; elsewhere these
// answer that nothing is there and the app keeps the shortcut off.
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
pub mod os;
#[cfg(not(target_os = "macos"))]
#[path = "unsupported.rs"]
pub mod os;

/// Whether this system can dictate at all.
pub const SUPPORTED: bool = cfg!(target_os = "macos");
