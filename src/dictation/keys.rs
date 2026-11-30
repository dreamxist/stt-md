//! The dictation shortcut: a single modifier key pressed on its own.
//!
//! `global-hotkey` only registers key + modifiers chords, so a lone right
//! Command never reaches it. The event tap in `tap.rs` feeds raw macOS
//! keyboard events through [`classify`] into [`Shortcut`], which is pure and
//! takes the time as an argument so the timings can be tested.

/// macOS virtual keycodes (`kVK_*` in Carbon's `Events.h`).
pub mod keycode {
    pub const RIGHT_COMMAND: u16 = 0x36;
    pub const LEFT_COMMAND: u16 = 0x37;
    pub const LEFT_SHIFT: u16 = 0x38;
    pub const LEFT_OPTION: u16 = 0x3A;
    pub const LEFT_CONTROL: u16 = 0x3B;
    pub const RIGHT_SHIFT: u16 = 0x3C;
    pub const RIGHT_OPTION: u16 = 0x3D;
    pub const RIGHT_CONTROL: u16 = 0x3E;
    pub const FUNCTION: u16 = 0x3F;
    pub const ESCAPE: u16 = 0x35;
    pub const V: u16 = 0x09;
}

/// Device-dependent bits of `CGEventFlags` (`NX_DEVICE*KEYMASK` in IOKit's
/// `IOLLEvent.h`). The device-independent `kCGEventFlagMaskCommand` is set
/// for either Command key, so only these tell left from right.
mod device_flag {
    pub const LEFT_CONTROL: u64 = 0x0000_0001;
    pub const LEFT_SHIFT: u64 = 0x0000_0002;
    pub const RIGHT_SHIFT: u64 = 0x0000_0004;
    pub const LEFT_COMMAND: u64 = 0x0000_0008;
    pub const RIGHT_COMMAND: u64 = 0x0000_0010;
    pub const LEFT_OPTION: u64 = 0x0000_0020;
    pub const RIGHT_OPTION: u64 = 0x0000_0040;
    pub const RIGHT_CONTROL: u64 = 0x0000_2000;
    /// Fn is left out: macOS sets it for arrow and function keys too.
    pub const ALL_MODIFIERS: u64 =
        LEFT_CONTROL | LEFT_SHIFT | RIGHT_SHIFT | LEFT_COMMAND | RIGHT_COMMAND | LEFT_OPTION | RIGHT_OPTION | RIGHT_CONTROL;
    /// `kCGEventFlagMaskSecondaryFn`.
    pub const FUNCTION: u64 = 0x0080_0000;
}

/// `CGEventType` values the tap listens to.
pub mod event_type {
    pub const KEY_DOWN: u32 = 10;
    pub const KEY_UP: u32 = 11;
    pub const FLAGS_CHANGED: u32 = 12;
}

/// The key that starts a dictation, as written in `config.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKey {
    RightCommand,
    LeftCommand,
    RightOption,
    LeftOption,
    RightControl,
    LeftControl,
    RightShift,
    LeftShift,
    Function,
}

impl TriggerKey {
    pub const ALL: [TriggerKey; 9] = [
        TriggerKey::RightCommand,
        TriggerKey::LeftCommand,
        TriggerKey::RightOption,
        TriggerKey::LeftOption,
        TriggerKey::RightControl,
        TriggerKey::LeftControl,
        TriggerKey::RightShift,
        TriggerKey::LeftShift,
        TriggerKey::Function,
    ];

    pub fn parse(word: &str) -> Option<Self> {
        let w = word.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        let key = match w.as_str() {
            "right_command" | "right_cmd" | "rcmd" => Self::RightCommand,
            "left_command" | "left_cmd" | "lcmd" => Self::LeftCommand,
            "right_option" | "right_alt" | "ropt" => Self::RightOption,
            "left_option" | "left_alt" | "lopt" => Self::LeftOption,
            "right_control" | "right_ctrl" | "rctrl" => Self::RightControl,
            "left_control" | "left_ctrl" | "lctrl" => Self::LeftControl,
            "right_shift" | "rshift" => Self::RightShift,
            "left_shift" | "lshift" => Self::LeftShift,
            "fn" | "function" | "globe" => Self::Function,
            _ => return None,
        };
        Some(key)
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::RightCommand => "right_command",
            Self::LeftCommand => "left_command",
            Self::RightOption => "right_option",
            Self::LeftOption => "left_option",
            Self::RightControl => "right_control",
            Self::LeftControl => "left_control",
            Self::RightShift => "right_shift",
            Self::LeftShift => "left_shift",
            Self::Function => "fn",
        }
    }

    /// How the window and the README name it.
    pub fn label(self) -> &'static str {
        match self {
            Self::RightCommand => "⌘ derecho",
            Self::LeftCommand => "⌘ izquierdo",
            Self::RightOption => "⌥ derecho",
            Self::LeftOption => "⌥ izquierdo",
            Self::RightControl => "⌃ derecho",
            Self::LeftControl => "⌃ izquierdo",
            Self::RightShift => "⇧ derecho",
            Self::LeftShift => "⇧ izquierdo",
            Self::Function => "fn",
        }
    }

    pub fn keycode(self) -> u16 {
        use keycode::*;
        match self {
            Self::RightCommand => RIGHT_COMMAND,
            Self::LeftCommand => LEFT_COMMAND,
            Self::RightOption => RIGHT_OPTION,
            Self::LeftOption => LEFT_OPTION,
            Self::RightControl => RIGHT_CONTROL,
            Self::LeftControl => LEFT_CONTROL,
            Self::RightShift => RIGHT_SHIFT,
            Self::LeftShift => LEFT_SHIFT,
            Self::Function => FUNCTION,
        }
    }

    fn device_flag(self) -> u64 {
        use device_flag::*;
        match self {
            Self::RightCommand => RIGHT_COMMAND,
            Self::LeftCommand => LEFT_COMMAND,
            Self::RightOption => RIGHT_OPTION,
            Self::LeftOption => LEFT_OPTION,
            Self::RightControl => RIGHT_CONTROL,
            Self::LeftControl => LEFT_CONTROL,
            Self::RightShift => RIGHT_SHIFT,
            Self::LeftShift => LEFT_SHIFT,
            Self::Function => FUNCTION,
        }
    }
}

/// A raw keyboard event, reduced to what the shortcut cares about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    TriggerDown,
    TriggerUp,
    Escape,
    /// Any other key or modifier: while the trigger is held it makes the
    /// press a chord (⌘C with the right Command), not a dictation.
    Other,
}

/// Turn a `CGEvent` (type, keycode, flags) into a [`KeyEvent`]. `None` for
/// events that never matter, such as key-up of ordinary keys.
pub fn classify(event_type: u32, keycode: u16, flags: u64, trigger: TriggerKey) -> Option<KeyEvent> {
    match event_type {
        event_type::FLAGS_CHANGED if keycode == trigger.keycode() => {
            // Shift (or any other modifier) already held: ⇧⌘ is the start
            // of a shortcut, not a dictation.
            let others = device_flag::ALL_MODIFIERS & !trigger.device_flag();
            if flags & trigger.device_flag() != 0 && flags & others != 0 {
                Some(KeyEvent::Other)
            } else if flags & trigger.device_flag() != 0 {
                Some(KeyEvent::TriggerDown)
            } else {
                Some(KeyEvent::TriggerUp)
            }
        }
        event_type::FLAGS_CHANGED => Some(KeyEvent::Other),
        event_type::KEY_DOWN if keycode == keycode::ESCAPE => Some(KeyEvent::Escape),
        event_type::KEY_DOWN => Some(KeyEvent::Other),
        _ => None,
    }
}

/// What the app should do in response to a key event or the passage of time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// The trigger went down: start capturing now so the first word is not
    /// lost, but keep quiet (no pill, no sound) until it is confirmed.
    Begin,
    /// It is a dictation (a tap, or held past the tap threshold): show it.
    Confirm,
    /// It was a chord or a stray press: drop the capture without a trace.
    Discard,
    /// Finish and transcribe.
    Stop,
    /// Esc: throw the dictation away.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    /// Trigger down, not yet known whether tap, hold or chord.
    Pressed { at_ms: u64 },
    /// Held past the tap threshold: push to talk, stops on release.
    Holding,
    /// Tapped: recording until the next tap.
    Toggled,
    /// Trigger down again while toggled; a release stops, another key means
    /// it was a chord typed mid-dictation and the dictation goes on.
    ToggledPressed,
}

/// Tap toggles, hold is push to talk, chords are ignored, Esc cancels.
#[derive(Debug, Clone)]
pub struct Shortcut {
    tap_max_ms: u64,
    state: State,
}

impl Shortcut {
    pub fn new(tap_max_ms: u64) -> Self {
        Self { tap_max_ms: tap_max_ms.max(1), state: State::Idle }
    }

    pub fn is_idle(&self) -> bool {
        self.state == State::Idle
    }

    /// The app finished or failed the dictation on its own (a meeting
    /// started, the mic broke): forget it so the next press starts fresh.
    pub fn reset(&mut self) {
        self.state = State::Idle;
    }

    pub fn on_event(&mut self, event: KeyEvent, now_ms: u64) -> Option<Action> {
        use KeyEvent::*;
        let (next, action) = match (self.state, event) {
            (State::Idle, TriggerDown) => (State::Pressed { at_ms: now_ms }, Some(Action::Begin)),
            (State::Idle, _) => (State::Idle, None),

            (State::Pressed { .. }, Other | Escape) => (State::Idle, Some(Action::Discard)),
            (State::Pressed { at_ms }, TriggerUp) => {
                if now_ms.saturating_sub(at_ms) < self.tap_max_ms {
                    (State::Toggled, Some(Action::Confirm))
                } else {
                    // A long press that `tick` never saw (no tick in between)
                    // is still a hold: confirm and stop in one go.
                    (State::Idle, Some(Action::Stop))
                }
            }
            (State::Pressed { at_ms }, TriggerDown) => (State::Pressed { at_ms }, None),

            (State::Holding, TriggerUp) => (State::Idle, Some(Action::Stop)),
            (State::Holding, Escape) => (State::Idle, Some(Action::Cancel)),
            // Typing while holding to talk is unusual but not a chord any
            // more: the dictation is already on screen.
            (State::Holding, _) => (State::Holding, None),

            (State::Toggled, TriggerDown) => (State::ToggledPressed, None),
            (State::Toggled, Escape) => (State::Idle, Some(Action::Cancel)),
            (State::Toggled, _) => (State::Toggled, None),

            (State::ToggledPressed, TriggerUp) => (State::Idle, Some(Action::Stop)),
            (State::ToggledPressed, Escape) => (State::Idle, Some(Action::Cancel)),
            (State::ToggledPressed, Other) => (State::Toggled, None),
            (State::ToggledPressed, TriggerDown) => (State::ToggledPressed, None),
        };
        self.state = next;
        action
    }

    /// Called often (each event-loop tick): a press held past the threshold
    /// becomes push to talk without waiting for the release.
    pub fn tick(&mut self, now_ms: u64) -> Option<Action> {
        match self.state {
            State::Pressed { at_ms } if now_ms.saturating_sub(at_ms) >= self.tap_max_ms => {
                self.state = State::Holding;
                Some(Action::Confirm)
            }
            _ => None,
        }
    }

    /// The pill's stop button or the menu: same as a tap while toggled.
    pub fn stop_from_ui(&mut self) -> Option<Action> {
        match self.state {
            State::Idle => None,
            _ => {
                self.state = State::Idle;
                Some(Action::Stop)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyEvent::*;

    const RCMD_DOWN_FLAGS: u64 = 0x0010_0000 | device_flag::RIGHT_COMMAND;
    const LCMD_DOWN_FLAGS: u64 = 0x0010_0000 | device_flag::LEFT_COMMAND;

    #[test]
    fn right_command_is_told_apart_from_left_command() {
        let t = TriggerKey::RightCommand;
        let fc = event_type::FLAGS_CHANGED;
        assert_eq!(classify(fc, keycode::RIGHT_COMMAND, RCMD_DOWN_FLAGS, t), Some(TriggerDown));
        assert_eq!(classify(fc, keycode::RIGHT_COMMAND, 0, t), Some(TriggerUp));
        assert_eq!(classify(fc, keycode::LEFT_COMMAND, LCMD_DOWN_FLAGS, t), Some(Other));
        // Left Command still held while the right one is released.
        assert_eq!(classify(fc, keycode::RIGHT_COMMAND, LCMD_DOWN_FLAGS, t), Some(TriggerUp));
    }

    #[test]
    fn the_trigger_pressed_while_another_modifier_is_held_is_not_a_dictation() {
        let t = TriggerKey::RightCommand;
        let fc = event_type::FLAGS_CHANGED;
        let shift = 0x0002_0000 | device_flag::LEFT_SHIFT;
        assert_eq!(classify(fc, keycode::RIGHT_COMMAND, RCMD_DOWN_FLAGS | shift, t), Some(Other));
        assert_eq!(classify(fc, keycode::RIGHT_COMMAND, RCMD_DOWN_FLAGS | LCMD_DOWN_FLAGS, t), Some(Other));
        assert_eq!(classify(fc, keycode::RIGHT_COMMAND, shift, t), Some(TriggerUp));
        let mut s = Shortcut::new(300);
        assert_eq!(s.on_event(Other, 0), None);
        assert_eq!(s.on_event(TriggerUp, 100), None);
        assert!(s.is_idle());
    }

    #[test]
    fn other_keys_and_escape_are_classified() {
        let t = TriggerKey::RightCommand;
        assert_eq!(classify(event_type::KEY_DOWN, keycode::V, RCMD_DOWN_FLAGS, t), Some(Other));
        assert_eq!(classify(event_type::KEY_DOWN, keycode::ESCAPE, 0, t), Some(Escape));
        assert_eq!(classify(event_type::KEY_UP, keycode::V, 0, t), None);
    }

    #[test]
    fn a_quick_tap_toggles_and_the_next_tap_stops() {
        let mut s = Shortcut::new(300);
        assert_eq!(s.on_event(TriggerDown, 0), Some(Action::Begin));
        assert_eq!(s.tick(100), None);
        assert_eq!(s.on_event(TriggerUp, 150), Some(Action::Confirm));
        assert_eq!(s.tick(5_000), None);
        assert_eq!(s.on_event(TriggerDown, 20_000), None);
        assert_eq!(s.on_event(TriggerUp, 20_100), Some(Action::Stop));
        assert!(s.is_idle());
    }

    #[test]
    fn holding_is_push_to_talk() {
        let mut s = Shortcut::new(300);
        assert_eq!(s.on_event(TriggerDown, 0), Some(Action::Begin));
        assert_eq!(s.tick(299), None);
        assert_eq!(s.tick(300), Some(Action::Confirm));
        assert_eq!(s.tick(400), None);
        assert_eq!(s.on_event(TriggerUp, 30_000), Some(Action::Stop));
        assert!(s.is_idle());
    }

    #[test]
    fn a_long_press_without_ticks_still_stops_on_release() {
        let mut s = Shortcut::new(300);
        s.on_event(TriggerDown, 0);
        assert_eq!(s.on_event(TriggerUp, 900), Some(Action::Stop));
    }

    #[test]
    fn the_threshold_is_configurable() {
        let mut s = Shortcut::new(500);
        s.on_event(TriggerDown, 0);
        assert_eq!(s.tick(400), None);
        assert_eq!(s.on_event(TriggerUp, 450), Some(Action::Confirm));
    }

    #[test]
    fn command_plus_another_key_is_a_chord_not_a_dictation() {
        let mut s = Shortcut::new(300);
        assert_eq!(s.on_event(TriggerDown, 0), Some(Action::Begin));
        assert_eq!(s.on_event(Other, 50), Some(Action::Discard));
        assert_eq!(s.on_event(TriggerUp, 120), None);
        assert!(s.is_idle());
        // Same with a chord held longer than a tap, before any tick.
        s.on_event(TriggerDown, 1_000);
        assert_eq!(s.on_event(Other, 1_800), Some(Action::Discard));
        assert_eq!(s.on_event(TriggerUp, 1_900), None);
    }

    #[test]
    fn escape_cancels_a_toggled_or_held_dictation() {
        let mut s = Shortcut::new(300);
        s.on_event(TriggerDown, 0);
        s.on_event(TriggerUp, 100);
        assert_eq!(s.on_event(Escape, 3_000), Some(Action::Cancel));
        assert!(s.is_idle());

        s.on_event(TriggerDown, 10_000);
        s.tick(10_400);
        assert_eq!(s.on_event(Escape, 12_000), Some(Action::Cancel));
        assert_eq!(s.on_event(TriggerUp, 12_100), None);
        assert!(s.is_idle());
    }

    #[test]
    fn a_chord_typed_mid_dictation_does_not_stop_it() {
        let mut s = Shortcut::new(300);
        s.on_event(TriggerDown, 0);
        s.on_event(TriggerUp, 100);
        // ⌘Tab with the right Command while toggled.
        assert_eq!(s.on_event(TriggerDown, 5_000), None);
        assert_eq!(s.on_event(Other, 5_050), None);
        assert_eq!(s.on_event(TriggerUp, 5_200), None);
        assert!(!s.is_idle());
        assert_eq!(s.on_event(TriggerDown, 9_000), None);
        assert_eq!(s.on_event(TriggerUp, 9_100), Some(Action::Stop));
    }

    #[test]
    fn typing_while_toggled_is_ignored() {
        let mut s = Shortcut::new(300);
        s.on_event(TriggerDown, 0);
        s.on_event(TriggerUp, 100);
        assert_eq!(s.on_event(Other, 2_000), None);
        assert_eq!(s.stop_from_ui(), Some(Action::Stop));
        assert_eq!(s.stop_from_ui(), None);
    }

    #[test]
    fn trigger_keys_parse_from_config_words() {
        assert_eq!(TriggerKey::parse("right_command"), Some(TriggerKey::RightCommand));
        assert_eq!(TriggerKey::parse("Right Cmd"), Some(TriggerKey::RightCommand));
        assert_eq!(TriggerKey::parse("fn"), Some(TriggerKey::Function));
        assert_eq!(TriggerKey::parse("cmd+r"), None);
        for k in TriggerKey::ALL {
            assert_eq!(TriggerKey::parse(k.word()), Some(k));
        }
    }
}
