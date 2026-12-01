//! Dictation on a system it has not been brought to yet: the same names as
//! `macos.rs`, none of which does anything. The app never turns the
//! shortcut on here (see `dictation::SUPPORTED`), so these only have to build.

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use super::clipboard::{Item, Keystrokes, Pasteboard};
use super::hotkey::{Command, Machine, TriggerKey};

#[derive(Clone)]
pub struct Hotkey {
    machine: Arc<Mutex<Machine>>,
}

impl Hotkey {
    pub fn reset(&self) {
        self.machine.lock().reset();
    }
}

/// Listens for nothing: there is no key to hear here.
pub fn listen(
    _trigger: TriggerKey,
    tap: Duration,
    chord: Duration,
    _on_command: impl Fn(Command) + Send + 'static,
) -> Hotkey {
    Hotkey { machine: Arc::new(Mutex::new(Machine::new(tap, chord))) }
}

pub struct SystemPasteboard;

impl Pasteboard for SystemPasteboard {
    fn snapshot(&self) -> Vec<Item> {
        Vec::new()
    }

    fn write_text(&self, _text: &str) -> i64 {
        0
    }

    fn change_count(&self) -> i64 {
        0
    }

    fn restore(&self, _items: &[Item]) {}
}

pub struct SystemKeys;

impl Keystrokes for SystemKeys {
    fn allowed(&self) -> bool {
        false
    }

    fn paste(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrontApp {
    pub name: String,
    pub bundle_id: String,
    pub pid: i32,
}

pub fn frontmost_app() -> Option<FrontApp> {
    None
}

pub fn activate(_bundle_id: &str) -> bool {
    false
}

pub fn window_title(_pid: i32) -> Option<String> {
    None
}

pub fn selected_text() -> Option<String> {
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grant {
    Granted,
    Denied,
    NotAsked,
}

impl Grant {
    pub fn word(self) -> &'static str {
        match self {
            Self::Granted => "ok",
            Self::Denied => "falta",
            Self::NotAsked => "sin_pedir",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Microphone,
    Accessibility,
    InputMonitoring,
}

impl Permission {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "mic" => Some(Self::Microphone),
            "accessibility" => Some(Self::Accessibility),
            "input" => Some(Self::InputMonitoring),
            _ => None,
        }
    }

    /// Nothing to grant: the window does not show these rows here.
    pub fn state(self) -> Grant {
        Grant::Granted
    }

    pub fn open_settings(self) {}
}
