//! The `[dictation]` block of `config.toml`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::keys::TriggerKey;
use super::text::Replacement;

/// What a mode does with the raw transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModeKind {
    /// Whisper's text with only vocabulary and replacements applied.
    Raw,
    /// An LLM pass that cleans the text, using the frontmost app as context.
    Clean,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeDef {
    pub kind: ModeKind,
    /// Extra instructions appended to the cleanup prompt (`clean` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

pub const DEFAULT_MODE: &str = "super";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationConfig {
    /// Off turns the event tap off entirely, so the app never asks for
    /// Input Monitoring.
    pub enabled: bool,
    /// The modifier pressed on its own: `right_command`, `left_option`, `fn`…
    pub key: String,
    /// Presses shorter than this toggle; longer ones are push to talk.
    pub tap_max_ms: u64,
    pub mode: String,
    pub modes: BTreeMap<String, ModeDef>,
    /// Whisper model for dictation, in the models folder. A smaller model
    /// than the meeting one keeps the wait after release short; if it is
    /// missing the meeting model is used.
    pub whisper_model_filename: String,
    /// Minutes the whisper model stays loaded after the last dictation.
    pub unload_after_min: u64,
    /// Days each dictation's audio is kept; 0 keeps none.
    pub keep_audio_days: u32,
    /// Send the text selected in the frontmost app to the LLM as context.
    /// Off by default: it reads whatever is selected, which may be private.
    pub send_selected_text: bool,
    /// Paste with ⌘V after putting the text on the pasteboard.
    pub paste: bool,
    /// Put back what was on the pasteboard after pasting.
    pub restore_clipboard: bool,
    pub vocabulary: Vec<String>,
    pub replacements: Vec<Replacement>,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            key: TriggerKey::RightCommand.word().to_string(),
            tap_max_ms: 300,
            mode: DEFAULT_MODE.to_string(),
            modes: default_modes(),
            whisper_model_filename: "ggml-large-v3-turbo-q5_0.bin".to_string(),
            unload_after_min: 15,
            keep_audio_days: 7,
            send_selected_text: false,
            paste: true,
            restore_clipboard: true,
            vocabulary: Vec::new(),
            replacements: Vec::new(),
        }
    }
}

fn default_modes() -> BTreeMap<String, ModeDef> {
    BTreeMap::from([
        ("voz".to_string(), ModeDef { kind: ModeKind::Raw, instructions: None }),
        ("super".to_string(), ModeDef { kind: ModeKind::Clean, instructions: None }),
    ])
}

/// The mode a dictation runs in, resolved from the config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mode {
    pub name: String,
    pub kind: ModeKind,
    pub instructions: Option<String>,
}

impl DictationConfig {
    pub fn trigger(&self) -> Option<TriggerKey> {
        TriggerKey::parse(&self.key)
    }

    /// Every mode: the built-in `voz` and `super` plus whatever the config
    /// defines; a config entry with a built-in name replaces it.
    pub fn all_modes(&self) -> BTreeMap<String, ModeDef> {
        let mut modes = default_modes();
        for (name, def) in &self.modes {
            modes.insert(name.trim().to_lowercase(), def.clone());
        }
        modes
    }

    /// The active mode. An unknown name falls back to `super` instead of
    /// failing, because a typo in the config must not stop dictation.
    pub fn active_mode(&self) -> Mode {
        self.mode_named(&self.mode)
            .or_else(|| self.mode_named(DEFAULT_MODE))
            .expect("the built-in modes always exist")
    }

    pub fn mode_named(&self, name: &str) -> Option<Mode> {
        let name = name.trim().to_lowercase();
        self.all_modes().remove(&name).map(|def| Mode {
            name,
            kind: def.kind,
            instructions: def.instructions,
        })
    }

    pub fn mode_names(&self) -> Vec<String> {
        self.all_modes().into_keys().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct Wrapper {
        #[serde(default)]
        dictation: DictationConfig,
    }

    #[test]
    fn a_config_without_a_dictation_block_gets_the_defaults() {
        let w: Wrapper = toml::from_str("").unwrap();
        let d = w.dictation;
        assert!(d.enabled);
        assert_eq!(d.trigger(), Some(TriggerKey::RightCommand));
        assert_eq!(d.tap_max_ms, 300);
        assert_eq!(d.keep_audio_days, 7);
        assert!(!d.send_selected_text);
        assert_eq!(d.active_mode().name, "super");
        assert_eq!(d.active_mode().kind, ModeKind::Clean);
    }

    #[test]
    fn modes_parse_from_config_and_extend_the_built_in_ones() {
        let w: Wrapper = toml::from_str(
            r#"
[dictation]
mode = "Voz"
key = "left_option"
tap_max_ms = 250

[dictation.modes.correo]
kind = "clean"
instructions = "Formato de correo."

[[dictation.replacements]]
original = "zorbi"
with = "Zorbix"
"#,
        )
        .unwrap();
        let d = w.dictation;
        assert_eq!(d.active_mode().kind, ModeKind::Raw);
        assert_eq!(d.trigger(), Some(TriggerKey::LeftOption));
        assert_eq!(d.tap_max_ms, 250);
        assert_eq!(d.mode_names(), vec!["correo", "super", "voz"]);
        let correo = d.mode_named("correo").unwrap();
        assert_eq!(correo.instructions.as_deref(), Some("Formato de correo."));
        assert_eq!(d.replacements[0].with, "Zorbix");
    }

    #[test]
    fn an_unknown_mode_falls_back_to_super() {
        let d = DictationConfig { mode: "nada".into(), ..Default::default() };
        assert_eq!(d.active_mode().name, "super");
    }

    #[test]
    fn an_unknown_mode_kind_is_a_config_error() {
        let r: Result<Wrapper, _> = toml::from_str("[dictation.modes.x]\nkind = \"magic\"\n");
        assert!(r.is_err());
    }
}
