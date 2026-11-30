//! The dictation shortcut: one modifier key, pressed alone.
//!
//! Two pure halves. [`Classifier`] turns what the event tap sees into the
//! four things that matter (the key went down, it came up, something else
//! was pressed, Esc), and [`Machine`] turns those, with their times, into
//! start, stop and cancel.

use std::time::Duration;

const KEYCODE_ESCAPE: u16 = 53;
const KEYCODE_CAPS_LOCK: u16 = 57;

// Device-independent modifier bits of an event's flags.
const FLAG_SHIFT: u64 = 0x2_0000;
const FLAG_CONTROL: u64 = 0x4_0000;
const FLAG_OPTION: u64 = 0x8_0000;
const FLAG_COMMAND: u64 = 0x10_0000;
const FLAG_FN: u64 = 0x80_0000;
const ALL_MODIFIERS: u64 = FLAG_SHIFT | FLAG_CONTROL | FLAG_OPTION | FLAG_COMMAND | FLAG_FN;

/// A modifier key, left and right told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKey {
    RightCommand,
    LeftCommand,
    RightOption,
    LeftOption,
    RightShift,
    LeftShift,
    RightControl,
    LeftControl,
    Fn,
}

const ALL_KEYS: [TriggerKey; 9] = [
    TriggerKey::RightCommand,
    TriggerKey::LeftCommand,
    TriggerKey::RightOption,
    TriggerKey::LeftOption,
    TriggerKey::RightShift,
    TriggerKey::LeftShift,
    TriggerKey::RightControl,
    TriggerKey::LeftControl,
    TriggerKey::Fn,
];

impl TriggerKey {
    /// "right_cmd", "right-command", "Right Option"… `None` for anything
    /// else, which turns the shortcut off.
    pub fn parse(spec: &str) -> Option<Self> {
        let spec = spec.trim().to_lowercase().replace(['-', ' '], "_");
        if spec == "fn" || spec == "globe" {
            return Some(Self::Fn);
        }
        let (side, key) = spec.split_once('_')?;
        Some(match (side, key) {
            ("right", "cmd" | "command") => Self::RightCommand,
            ("left", "cmd" | "command") => Self::LeftCommand,
            ("right", "option" | "alt" | "opt") => Self::RightOption,
            ("left", "option" | "alt" | "opt") => Self::LeftOption,
            ("right", "shift") => Self::RightShift,
            ("left", "shift") => Self::LeftShift,
            ("right", "control" | "ctrl") => Self::RightControl,
            ("left", "control" | "ctrl") => Self::LeftControl,
            _ => return None,
        })
    }

    /// As the window and the README name it.
    pub fn label(self) -> &'static str {
        match self {
            Self::RightCommand => "⌘ derecho",
            Self::LeftCommand => "⌘ izquierdo",
            Self::RightOption => "⌥ derecho",
            Self::LeftOption => "⌥ izquierdo",
            Self::RightShift => "⇧ derecho",
            Self::LeftShift => "⇧ izquierdo",
            Self::RightControl => "⌃ derecho",
            Self::LeftControl => "⌃ izquierdo",
            Self::Fn => "fn",
        }
    }

    /// Virtual keycode a `flagsChanged` event carries for this key.
    pub fn keycode(self) -> u16 {
        match self {
            Self::RightCommand => 54,
            Self::LeftCommand => 55,
            Self::LeftShift => 56,
            Self::LeftOption => 58,
            Self::LeftControl => 59,
            Self::RightShift => 60,
            Self::RightOption => 61,
            Self::RightControl => 62,
            Self::Fn => 63,
        }
    }

    /// The bit of the flags that says this very key is down. The left and
    /// right keys share the device-independent bit and differ only in these
    /// (`NX_DEVICE…KEYMASK` in IOKit's `IOLLEvent.h`).
    fn own_bit(self) -> u64 {
        match self {
            Self::LeftControl => 0x1,
            Self::LeftShift => 0x2,
            Self::RightShift => 0x4,
            Self::LeftCommand => 0x8,
            Self::RightCommand => 0x10,
            Self::LeftOption => 0x20,
            Self::RightOption => 0x40,
            Self::RightControl => 0x2000,
            Self::Fn => FLAG_FN,
        }
    }

    /// The device-independent bit both keys of the pair set.
    fn family_bit(self) -> u64 {
        match self {
            Self::RightCommand | Self::LeftCommand => FLAG_COMMAND,
            Self::RightOption | Self::LeftOption => FLAG_OPTION,
            Self::RightShift | Self::LeftShift => FLAG_SHIFT,
            Self::RightControl | Self::LeftControl => FLAG_CONTROL,
            Self::Fn => FLAG_FN,
        }
    }

    fn twin(self) -> Option<Self> {
        Some(match self {
            Self::RightCommand => Self::LeftCommand,
            Self::LeftCommand => Self::RightCommand,
            Self::RightOption => Self::LeftOption,
            Self::LeftOption => Self::RightOption,
            Self::RightShift => Self::LeftShift,
            Self::LeftShift => Self::RightShift,
            Self::RightControl => Self::LeftControl,
            Self::LeftControl => Self::RightControl,
            Self::Fn => return None,
        })
    }

    fn from_keycode(keycode: u16) -> Option<Self> {
        ALL_KEYS.into_iter().find(|k| k.keycode() == keycode)
    }
}

/// What the event tap hands over, already stripped of everything macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawEvent {
    /// A modifier went down or came up. `flags` is the event's full flags,
    /// device-dependent bits included.
    FlagsChanged { keycode: u16, flags: u64 },
    KeyDown { keycode: u16 },
    MouseDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    /// The trigger went down with nothing else held.
    TriggerDown,
    TriggerUp,
    /// Any other key, modifier or mouse button went down.
    Other,
    Escape,
}

pub struct Classifier {
    trigger: TriggerKey,
    down: bool,
}

impl Classifier {
    pub fn new(trigger: TriggerKey) -> Self {
        Self { trigger, down: false }
    }

    pub fn classify(&mut self, event: RawEvent) -> Option<KeyEvent> {
        match event {
            RawEvent::MouseDown => Some(KeyEvent::Other),
            RawEvent::KeyDown { keycode: KEYCODE_ESCAPE } => Some(KeyEvent::Escape),
            RawEvent::KeyDown { .. } => Some(KeyEvent::Other),
            RawEvent::FlagsChanged { keycode, flags } if keycode == self.trigger.keycode() => {
                let pressed = flags & self.trigger.own_bit() != 0;
                match (pressed, self.down) {
                    (true, false) => {
                        self.down = true;
                        // Shift already held, or the other Command: this is
                        // the second key of a shortcut, not a press alone.
                        let others = flags & ALL_MODIFIERS & !self.trigger.family_bit() != 0;
                        let twin = self.trigger.twin().is_some_and(|t| flags & t.own_bit() != 0);
                        Some(if others || twin { KeyEvent::Other } else { KeyEvent::TriggerDown })
                    }
                    (false, true) => {
                        self.down = false;
                        Some(KeyEvent::TriggerUp)
                    }
                    _ => None,
                }
            }
            RawEvent::FlagsChanged { keycode, flags } => match TriggerKey::from_keycode(keycode) {
                // Only a press counts; letting go of Shift is not a key.
                Some(key) => (flags & key.own_bit() != 0).then_some(KeyEvent::Other),
                None if keycode == KEYCODE_CAPS_LOCK => Some(KeyEvent::Other),
                None => None,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Start,
    Stop,
    /// Throw away what was recorded.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    /// The trigger is down and a dictation started with it.
    Held { since: Duration },
    /// Started by a tap: recording with the key up, until the next tap.
    Latched,
    /// The press that will end a latched dictation when it is let go.
    LatchedHeld,
    /// That press turned out to be a shortcut; the dictation goes on.
    LatchedChord,
    /// Cancelled with the key still down: nothing until it comes up.
    Spent,
}

/// Tap to start and tap to stop, or hold and let go.
///
/// Recording starts on the way down, not once the press is known to be a tap
/// or a hold: waiting would cut the first syllable of every push-to-talk
/// dictation. A press that turns into a shortcut is undone with `Cancel`.
pub struct Machine {
    tap: Duration,
    chord: Duration,
    state: State,
}

impl Machine {
    pub fn new(tap: Duration, chord: Duration) -> Self {
        Self { tap, chord, state: State::Idle }
    }

    /// `at` is any monotonic clock; only differences are used.
    pub fn on(&mut self, event: KeyEvent, at: Duration) -> Option<Command> {
        use KeyEvent::*;
        let (next, command) = match (self.state, event) {
            (State::Idle, TriggerDown) => (State::Held { since: at }, Some(Command::Start)),
            (State::Held { since }, TriggerUp) => {
                if at.saturating_sub(since) < self.tap {
                    (State::Latched, None)
                } else {
                    (State::Idle, Some(Command::Stop))
                }
            }
            (State::Held { since }, Other) if at.saturating_sub(since) < self.chord => {
                (State::Spent, Some(Command::Cancel))
            }
            (State::Held { .. } | State::LatchedHeld | State::LatchedChord, Escape) => {
                (State::Spent, Some(Command::Cancel))
            }
            (State::Latched, TriggerDown) => (State::LatchedHeld, None),
            (State::Latched, Escape) => (State::Idle, Some(Command::Cancel)),
            (State::LatchedHeld, TriggerUp) => (State::Idle, Some(Command::Stop)),
            (State::LatchedHeld, Other) => (State::LatchedChord, None),
            (State::LatchedChord, TriggerUp) => (State::Latched, None),
            (State::Spent, TriggerUp) => (State::Idle, None),
            (state, _) => (state, None),
        };
        self.state = next;
        command
    }

    /// The app ended the dictation on its own (it failed to start, or ran
    /// into the time limit): the next press starts a new one.
    pub fn reset(&mut self) {
        self.state = match self.state {
            State::Held { .. } | State::LatchedHeld | State::LatchedChord | State::Spent => State::Spent,
            State::Idle | State::Latched => State::Idle,
        };
    }

    pub fn is_idle(&self) -> bool {
        self.state == State::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RIGHT_CMD_FLAGS: u64 = FLAG_COMMAND | 0x10;
    const LEFT_CMD_FLAGS: u64 = FLAG_COMMAND | 0x8;
    /// What the flags look like with no modifier held.
    const NO_FLAGS: u64 = 0x100;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn machine() -> Machine {
        Machine::new(ms(300), ms(1500))
    }

    fn flags(keycode: u16, flags: u64) -> RawEvent {
        RawEvent::FlagsChanged { keycode, flags }
    }

    /// Runs raw events through both halves.
    fn run(events: &[(u64, RawEvent)]) -> Vec<(u64, Command)> {
        let mut classifier = Classifier::new(TriggerKey::RightCommand);
        let mut machine = machine();
        events
            .iter()
            .filter_map(|&(at, raw)| Some((at, machine.on(classifier.classify(raw)?, ms(at))?)))
            .collect()
    }

    #[test]
    fn a_tap_starts_and_the_next_tap_stops() {
        let mut m = machine();
        assert_eq!(m.on(KeyEvent::TriggerDown, ms(1_000)), Some(Command::Start));
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(1_120)), None);
        assert!(!m.is_idle());
        // Typing or clicking while it listens changes nothing.
        assert_eq!(m.on(KeyEvent::Other, ms(5_000)), None);
        assert_eq!(m.on(KeyEvent::TriggerDown, ms(31_000)), None);
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(31_090)), Some(Command::Stop));
        assert!(m.is_idle());
    }

    #[test]
    fn a_hold_is_push_to_talk() {
        let mut m = machine();
        assert_eq!(m.on(KeyEvent::TriggerDown, ms(0)), Some(Command::Start));
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(24_000)), Some(Command::Stop));
        assert!(m.is_idle());
    }

    #[test]
    fn the_threshold_decides_between_tap_and_hold() {
        for (held, expected) in [(299, None), (300, Some(Command::Stop)), (301, Some(Command::Stop))] {
            let mut m = machine();
            m.on(KeyEvent::TriggerDown, ms(10_000));
            assert_eq!(m.on(KeyEvent::TriggerUp, ms(10_000 + held)), expected, "held {held} ms");
        }
        let mut quick = Machine::new(ms(150), ms(1500));
        quick.on(KeyEvent::TriggerDown, ms(0));
        assert_eq!(quick.on(KeyEvent::TriggerUp, ms(200)), Some(Command::Stop));
    }

    #[test]
    fn another_key_right_after_the_press_makes_it_a_shortcut() {
        let mut m = machine();
        assert_eq!(m.on(KeyEvent::TriggerDown, ms(0)), Some(Command::Start));
        assert_eq!(m.on(KeyEvent::Other, ms(180)), Some(Command::Cancel));
        // More keys of the same shortcut, then the release: nothing.
        assert_eq!(m.on(KeyEvent::Other, ms(400)), None);
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(600)), None);
        assert!(m.is_idle());
        // And the next press alone works.
        assert_eq!(m.on(KeyEvent::TriggerDown, ms(2_000)), Some(Command::Start));
    }

    #[test]
    fn a_stray_key_deep_into_a_hold_does_not_lose_the_dictation() {
        let mut m = machine();
        m.on(KeyEvent::TriggerDown, ms(0));
        assert_eq!(m.on(KeyEvent::Other, ms(1_499)), Some(Command::Cancel));
        let mut m = machine();
        m.on(KeyEvent::TriggerDown, ms(0));
        assert_eq!(m.on(KeyEvent::Other, ms(1_500)), None);
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(20_000)), Some(Command::Stop));
    }

    #[test]
    fn escape_cancels_in_every_state() {
        // While held.
        let mut m = machine();
        m.on(KeyEvent::TriggerDown, ms(0));
        assert_eq!(m.on(KeyEvent::Escape, ms(5_000)), Some(Command::Cancel));
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(6_000)), None);
        assert!(m.is_idle());
        // Latched by a tap.
        m.on(KeyEvent::TriggerDown, ms(10_000));
        m.on(KeyEvent::TriggerUp, ms(10_100));
        assert_eq!(m.on(KeyEvent::Escape, ms(12_000)), Some(Command::Cancel));
        assert!(m.is_idle());
        // Idle: Esc belongs to whatever app is in front.
        assert_eq!(m.on(KeyEvent::Escape, ms(13_000)), None);
    }

    #[test]
    fn a_shortcut_during_a_latched_dictation_does_not_stop_it() {
        let mut m = machine();
        m.on(KeyEvent::TriggerDown, ms(0));
        m.on(KeyEvent::TriggerUp, ms(100));
        // Right Command + Tab in the middle of it.
        assert_eq!(m.on(KeyEvent::TriggerDown, ms(8_000)), None);
        assert_eq!(m.on(KeyEvent::Other, ms(8_100)), None);
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(8_300)), None);
        assert!(!m.is_idle());
        assert_eq!(m.on(KeyEvent::TriggerDown, ms(20_000)), None);
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(20_100)), Some(Command::Stop));
    }

    #[test]
    fn a_dictation_the_app_ended_frees_the_key() {
        let mut m = machine();
        m.on(KeyEvent::TriggerDown, ms(0));
        m.reset();
        // The key is still down; its release must not stop anything.
        assert_eq!(m.on(KeyEvent::TriggerUp, ms(900)), None);
        assert_eq!(m.on(KeyEvent::TriggerDown, ms(2_000)), Some(Command::Start));
        m.on(KeyEvent::TriggerUp, ms(2_050));
        m.reset();
        assert!(m.is_idle());
    }

    #[test]
    fn right_command_is_told_from_left() {
        let mut c = Classifier::new(TriggerKey::RightCommand);
        assert_eq!(c.classify(flags(54, RIGHT_CMD_FLAGS)), Some(KeyEvent::TriggerDown));
        assert_eq!(c.classify(flags(54, NO_FLAGS)), Some(KeyEvent::TriggerUp));
        // The left key is just another key.
        assert_eq!(c.classify(flags(55, LEFT_CMD_FLAGS)), Some(KeyEvent::Other));
        assert_eq!(c.classify(flags(55, NO_FLAGS)), None);

        let mut left = Classifier::new(TriggerKey::LeftCommand);
        assert_eq!(left.classify(flags(54, RIGHT_CMD_FLAGS)), Some(KeyEvent::Other));
        assert_eq!(left.classify(flags(54, NO_FLAGS)), None);
        assert_eq!(left.classify(flags(55, LEFT_CMD_FLAGS)), Some(KeyEvent::TriggerDown));
    }

    #[test]
    fn the_trigger_pressed_over_another_modifier_is_not_a_press_alone() {
        let mut c = Classifier::new(TriggerKey::RightCommand);
        // Shift first, then right Command.
        assert_eq!(c.classify(flags(56, FLAG_SHIFT | 0x2)), Some(KeyEvent::Other));
        assert_eq!(c.classify(flags(54, RIGHT_CMD_FLAGS | FLAG_SHIFT | 0x2)), Some(KeyEvent::Other));
        assert_eq!(c.classify(flags(54, FLAG_SHIFT | 0x2)), Some(KeyEvent::TriggerUp));
        // Left Command held, then the right one.
        let mut c = Classifier::new(TriggerKey::RightCommand);
        assert_eq!(c.classify(flags(54, RIGHT_CMD_FLAGS | 0x8)), Some(KeyEvent::Other));
        // Releasing the left one while the right is down reports the right
        // key's code only when the right key itself changes.
        assert_eq!(c.classify(flags(55, RIGHT_CMD_FLAGS)), None);
    }

    #[test]
    fn keys_and_clicks_are_other_and_escape_is_escape() {
        let mut c = Classifier::new(TriggerKey::RightCommand);
        assert_eq!(c.classify(RawEvent::KeyDown { keycode: 8 }), Some(KeyEvent::Other));
        assert_eq!(c.classify(RawEvent::KeyDown { keycode: 53 }), Some(KeyEvent::Escape));
        assert_eq!(c.classify(RawEvent::MouseDown), Some(KeyEvent::Other));
        assert_eq!(c.classify(flags(57, 0x1_0000)), Some(KeyEvent::Other));
        // A repeat of the same state is not an event.
        c.classify(flags(54, RIGHT_CMD_FLAGS));
        assert_eq!(c.classify(flags(54, RIGHT_CMD_FLAGS)), None);
    }

    #[test]
    fn command_plus_a_letter_never_starts_a_dictation_that_survives() {
        // Right Command + C, as the tap reports it.
        let commands = run(&[
            (0, flags(54, RIGHT_CMD_FLAGS)),
            (90, RawEvent::KeyDown { keycode: 8 }),
            (200, flags(54, NO_FLAGS)),
        ]);
        assert_eq!(commands, vec![(0, Command::Start), (90, Command::Cancel)]);
        // Left Command + C: nothing at all.
        assert!(run(&[
            (0, flags(55, LEFT_CMD_FLAGS)),
            (90, RawEvent::KeyDown { keycode: 8 }),
            (200, flags(55, NO_FLAGS)),
        ])
        .is_empty());
        // Right Command + click.
        let commands = run(&[(0, flags(54, RIGHT_CMD_FLAGS)), (120, RawEvent::MouseDown), (300, flags(54, NO_FLAGS))]);
        assert_eq!(commands, vec![(0, Command::Start), (120, Command::Cancel)]);
    }

    #[test]
    fn the_whole_path_from_raw_events() {
        // Hold for four seconds.
        let hold = run(&[(0, flags(54, RIGHT_CMD_FLAGS)), (4_000, flags(54, NO_FLAGS))]);
        assert_eq!(hold, vec![(0, Command::Start), (4_000, Command::Stop)]);
        // Tap, talk, tap.
        let taps = run(&[
            (0, flags(54, RIGHT_CMD_FLAGS)),
            (110, flags(54, NO_FLAGS)),
            (30_000, flags(54, RIGHT_CMD_FLAGS)),
            (30_080, flags(54, NO_FLAGS)),
        ]);
        assert_eq!(taps, vec![(0, Command::Start), (30_080, Command::Stop)]);
    }

    #[test]
    fn key_names_parse() {
        assert_eq!(TriggerKey::parse("right_cmd"), Some(TriggerKey::RightCommand));
        assert_eq!(TriggerKey::parse(" Right-Command "), Some(TriggerKey::RightCommand));
        assert_eq!(TriggerKey::parse("left option"), Some(TriggerKey::LeftOption));
        assert_eq!(TriggerKey::parse("right_ctrl"), Some(TriggerKey::RightControl));
        assert_eq!(TriggerKey::parse("fn"), Some(TriggerKey::Fn));
        assert_eq!(TriggerKey::parse(""), None);
        assert_eq!(TriggerKey::parse("cmd"), None);
        assert_eq!(TriggerKey::parse("right_r"), None);
        assert_eq!(TriggerKey::RightCommand.label(), "⌘ derecho");
        for key in ALL_KEYS {
            assert_eq!(TriggerKey::from_keycode(key.keycode()), Some(key));
        }
    }
}
