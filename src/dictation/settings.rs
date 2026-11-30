//! The `[dictation]` table of `config.toml`.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use toml_edit::{Document, Item, Table};

use crate::llm::provider::{Endpoint, LlmConfig, ProviderKind};

pub const MODE_SUPER: &str = "super";
pub const MODE_VOZ: &str = "voz";

/// A word or phrase whisper keeps getting wrong, and what to write instead.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Replacement {
    pub original: String,
    pub with: String,
}

/// What happens to the transcript before it is pasted.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModeConfig {
    /// Whether the transcript goes through the language model.
    #[serde(default)]
    pub llm: bool,
    /// Instructions that replace the built-in ones. The dictation, the
    /// vocabulary and the app it is going into are added around them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DictationConfig {
    pub enabled: bool,
    /// The modifier that starts and stops a dictation when pressed alone:
    /// "right_cmd", "left_cmd", "right_option", "left_option", "right_shift",
    /// "left_shift", "right_control", "left_control" or "fn". Read at launch.
    pub key: String,
    /// A press shorter than this is a tap: the dictation goes on until the
    /// next tap. A longer one is push to talk and ends on release.
    pub tap_ms: u64,
    /// Another key pressed this soon after the modifier makes it an ordinary
    /// shortcut, and what was recorded is thrown away. Later than this the
    /// other key is ignored: nobody loses a long dictation to a stray key.
    pub chord_ms: u64,
    /// The mode a dictation uses unless another was picked in the window.
    pub mode: String,
    /// Whisper model for dictation, in the models folder. When the file is
    /// not there the meeting model is used.
    /// The default is large-v3-turbo quantized to 5 bits. Turbo is the
    /// fastest whisper that still gets Spanish right (four decoder layers
    /// instead of thirty-two); the quantized file is a third of the size of
    /// the meeting model, so it loads faster after an idle unload and holds
    /// less memory while it waits between dictations. The smaller models
    /// (`small`, `base`) are faster still but misspell too much Spanish to
    /// paste unread.
    pub whisper_model_filename: String,
    /// The model stays in memory this long after the last dictation, so the
    /// next one does not wait for it to load. 0 unloads it right away.
    pub unload_after_min: u64,
    /// Days the audio of each dictation is kept next to the history. 0 keeps
    /// no audio at all.
    pub keep_audio_days: u32,
    /// Model for the cleanup pass; `None` uses the summarizer's. Not read
    /// when `[dictation.llm]` is there, which names its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm_model: Option<String>,
    /// How long the cleanup may take before the next model, and in the end
    /// the raw text, is used instead.
    pub llm_timeout_secs: u64,
    /// Also send the text selected in the frontmost app to the model, as
    /// context. Read through the Accessibility API.
    pub selected_text_context: bool,
    /// How long the dictated text stays on the pasteboard after ⌘V before
    /// what was there is put back; the app in front needs a moment to read it.
    pub restore_clipboard_ms: u64,
    /// A dictation left running stops by itself after this many seconds.
    pub max_secs: u64,
    pub sounds: bool,
    /// How long after the key goes down the floating recorder and the
    /// sound wait. 0 is at once; a few hundred keeps them from flashing
    /// when the key is mostly used for ordinary shortcuts.
    pub announce_ms: u64,
    /// Load the whisper model when the app starts, so the first dictation
    /// does not wait for it. It is still let go after `unload_after_min`.
    pub preload_model: bool,
    /// Show what whisper heard in the floating recorder while the language
    /// model cleans it. Only the cleaned text is ever pasted.
    pub show_raw_in_pill: bool,
    /// Names and jargon, spelled the way they should be written.
    pub vocabulary: Vec<String>,
    pub replacements: Vec<Replacement>,
    pub modes: BTreeMap<String, ModeConfig>,
    /// The model that cleans dictations, when it is not the one that
    /// summarizes meetings: same shape as the top-level `[llm]`, read only
    /// by dictation. Absent, dictation follows `[llm]` and the older keys.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm: Option<LlmConfig>,
}

/// Writes `endpoint` as the `[dictation.llm]` table of `config`, keeping
/// the comments, everything else in the file and the table's own fallback.
pub fn set_llm(config: &str, endpoint: &Endpoint) -> Result<String> {
    let mut doc: Document = config.parse().context("config.toml no se pudo leer")?;
    if !doc.contains_key("dictation") {
        doc["dictation"] = Item::Table(Table::new());
    }
    let dictation = doc["dictation"].as_table_mut().context("«dictation» no es una tabla")?;
    if !dictation.get("llm").is_some_and(Item::is_table_like) {
        dictation["llm"] = Item::Table(Table::new());
    }
    // Table-like: written inline (`llm = { … }`) it is edited in place too.
    let llm = dictation["llm"].as_table_like_mut().context("«dictation.llm» no es una tabla")?;
    let text = |llm: &dyn toml_edit::TableLike, key: &str| {
        llm.get(key).and_then(Item::as_str).map(|s| s.trim().trim_end_matches('/').to_string())
    };
    // A name given by hand says where this provider's key is kept: it
    // stays while the provider does.
    let same_provider = text(llm, "base_url") == endpoint.base_url.as_deref().map(|u| u.trim_end_matches('/').to_string());
    llm.insert(
        "provider",
        toml_edit::value(match endpoint.provider {
            ProviderKind::Gemini => "gemini",
            ProviderKind::OpenaiCompatible => "openai_compatible",
        }),
    );
    llm.insert("model", toml_edit::value(endpoint.model.as_str()));
    for (key, value, keep) in [("base_url", &endpoint.base_url, false), ("name", &endpoint.name, same_provider)] {
        match value {
            Some(value) => {
                llm.insert(key, toml_edit::value(value.as_str()));
            }
            None if keep => {}
            None => {
                llm.remove(key);
            }
        }
    }
    Ok(doc.to_string())
}

/// Sets a yes-or-no key of the `[dictation]` table of `config`, keeping
/// the comments and everything else in the file.
pub fn set_flag(config: &str, key: &str, on: bool) -> Result<String> {
    let mut doc: Document = config.parse().context("config.toml no se pudo leer")?;
    if !doc.contains_key("dictation") {
        doc["dictation"] = Item::Table(Table::new());
    }
    let dictation = doc["dictation"].as_table_like_mut().context("«dictation» no es una tabla")?;
    match dictation.get_mut(key).and_then(Item::as_value_mut) {
        // In place, so a comment written after the value stays with it.
        Some(value) => {
            let decor = value.decor().clone();
            *value = on.into();
            *value.decor_mut() = decor;
        }
        None => {
            dictation.insert(key, toml_edit::value(on));
        }
    }
    Ok(doc.to_string())
}

fn builtin_mode(name: &str) -> Option<ModeConfig> {
    match name {
        MODE_SUPER => Some(ModeConfig { llm: true, prompt: None }),
        MODE_VOZ => Some(ModeConfig { llm: false, prompt: None }),
        _ => None,
    }
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            key: "right_cmd".to_string(),
            tap_ms: 300,
            chord_ms: 1500,
            mode: MODE_SUPER.to_string(),
            whisper_model_filename: "ggml-large-v3-turbo-q5_0.bin".to_string(),
            unload_after_min: 15,
            keep_audio_days: 7,
            llm_model: None,
            llm_timeout_secs: 12,
            selected_text_context: false,
            restore_clipboard_ms: 400,
            max_secs: 600,
            sounds: true,
            announce_ms: 0,
            preload_model: true,
            show_raw_in_pill: false,
            vocabulary: Vec::new(),
            replacements: Vec::new(),
            modes: [MODE_SUPER, MODE_VOZ]
                .into_iter()
                .filter_map(|name| Some((name.to_string(), builtin_mode(name)?)))
                .collect(),
            llm: None,
        }
    }
}

impl DictationConfig {
    /// A mode by name. `super` and `voz` exist even when the file does not
    /// list them, so a config that only adds a mode of its own keeps both.
    pub fn mode(&self, name: &str) -> Option<ModeConfig> {
        self.modes.get(name).cloned().or_else(|| builtin_mode(name))
    }

    /// Every mode that can be picked: the two built-in ones first.
    pub fn mode_names(&self) -> Vec<String> {
        let mut names = vec![MODE_SUPER.to_string(), MODE_VOZ.to_string()];
        names.extend(self.modes.keys().filter(|k| builtin_mode(k).is_none()).cloned());
        names
    }

    /// The mode in force: the one picked in the window when it still exists,
    /// else the configured one, else `super`.
    pub fn active_mode(&self, picked: Option<&str>) -> (String, ModeConfig) {
        [picked, Some(self.mode.as_str()), Some(MODE_SUPER)]
            .into_iter()
            .flatten()
            .map(str::trim)
            .find_map(|name| Some((name.to_string(), self.mode(name)?)))
            .expect("the built-in mode always resolves")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct File {
        #[serde(default)]
        dictation: DictationConfig,
    }

    fn parse(text: &str) -> DictationConfig {
        toml::from_str::<File>(text).unwrap().dictation
    }

    #[test]
    fn a_config_without_the_table_gets_the_defaults() {
        let cfg = parse("");
        assert_eq!(cfg, DictationConfig::default());
        assert!(cfg.enabled);
        assert_eq!((cfg.key.as_str(), cfg.tap_ms, cfg.keep_audio_days), ("right_cmd", 300, 7));
        assert_eq!(cfg.active_mode(None).0, "super");
        assert!(cfg.active_mode(None).1.llm);
        assert!(!cfg.mode("voz").unwrap().llm);
    }

    #[test]
    fn a_switch_of_the_window_is_one_key_of_the_table() {
        let before = "# mi configuración\n[dictation]\n# la tecla\nkey = \"right_cmd\"\n\n[dictation.modes.correo]\nllm = true\n";
        let on = set_flag(before, "show_raw_in_pill", true).unwrap();
        assert!(on.contains("# la tecla") && on.contains("# mi configuración"));
        let cfg = parse(&on);
        assert!(cfg.show_raw_in_pill);
        assert_eq!(cfg.key, "right_cmd");
        assert!(cfg.mode("correo").is_some());
        // Off again: the key is rewritten, not added twice.
        let off = set_flag(&on, "show_raw_in_pill", false).unwrap();
        assert!(!parse(&off).show_raw_in_pill);
        assert_eq!(off.matches("show_raw_in_pill").count(), 1);
        // A comment beside the value is the owner's, and stays.
        let noted = set_flag("[dictation]\nshow_raw_in_pill = false # solo en casa\n", "show_raw_in_pill", true).unwrap();
        assert_eq!(noted, "[dictation]\nshow_raw_in_pill = true # solo en casa\n");
        // No table yet, and a file that is not TOML.
        assert!(parse(&set_flag("", "show_raw_in_pill", true).unwrap()).show_raw_in_pill);
        assert!(set_flag("esto no es = = toml", "show_raw_in_pill", true).is_err());
        // What the floating recorder does unless the file says otherwise.
        let defaults = DictationConfig::default();
        assert_eq!((defaults.announce_ms, defaults.preload_model, defaults.show_raw_in_pill), (0, true, false));
    }

    #[test]
    fn a_partial_table_keeps_the_rest() {
        let cfg = parse("[dictation]\ntap_ms = 250\nmode = \"voz\"\nvocabulary = [\"Zorzal\"]\n");
        assert_eq!(cfg.tap_ms, 250);
        assert_eq!(cfg.chord_ms, 1500);
        assert_eq!(cfg.vocabulary, vec!["Zorzal"]);
        assert_eq!(cfg.active_mode(None).0, "voz");
    }

    #[test]
    fn modes_of_its_own_live_next_to_the_built_in_ones() {
        let cfg = parse(
            r#"
[dictation]
mode = "correo"

[dictation.modes.correo]
llm = true
prompt = "Redacta un correo breve."

[[dictation.replacements]]
original = "sorsal"
with = "Zorzal"
"#,
        );
        assert_eq!(cfg.mode_names(), vec!["super", "voz", "correo"]);
        let (name, mode) = cfg.active_mode(None);
        assert_eq!(name, "correo");
        assert_eq!(mode.prompt.as_deref(), Some("Redacta un correo breve."));
        // Not listed in the file, still there.
        assert_eq!(cfg.mode("voz"), Some(ModeConfig { llm: false, prompt: None }));
        assert_eq!(cfg.mode("no-existe"), None);
        assert_eq!(cfg.replacements, vec![Replacement { original: "sorsal".into(), with: "Zorzal".into() }]);
    }

    #[test]
    fn the_mode_picked_in_the_window_wins_while_it_exists() {
        let cfg = parse("[dictation]\nmode = \"voz\"\n");
        assert_eq!(cfg.active_mode(Some("super")).0, "super");
        assert_eq!(cfg.active_mode(Some("super\n")).0, "super");
        // A mode deleted from the file after it was picked.
        assert_eq!(cfg.active_mode(Some("correo")).0, "voz");
        let broken = parse("[dictation]\nmode = \"nada\"\n");
        assert_eq!(broken.active_mode(None).0, "super");
    }

    #[test]
    fn a_built_in_mode_can_be_redefined() {
        let cfg = parse("[dictation.modes.super]\nllm = true\nprompt = \"Solo puntuación.\"\n");
        assert_eq!(cfg.mode("super").unwrap().prompt.as_deref(), Some("Solo puntuación."));
        assert_eq!(cfg.mode_names(), vec!["super", "voz"]);
    }

    #[test]
    fn the_defaults_survive_a_trip_through_toml() {
        #[derive(Serialize)]
        struct Out<'a> {
            dictation: &'a DictationConfig,
        }
        let cfg = DictationConfig::default();
        let text = toml::to_string_pretty(&Out { dictation: &cfg }).unwrap();
        assert_eq!(parse(&text), cfg);
    }

    #[test]
    fn choosing_a_model_writes_the_dictation_llm_table_and_nothing_else() {
        let before = r#"# mi configuración
whisper_language = "es"

[llm]
provider = "gemini"
model = "gemini-de-prueba"

[dictation]
# la tecla
key = "right_cmd"
vocabulary = ["Zorzal"]
"#;
        let router = Endpoint {
            provider: ProviderKind::OpenaiCompatible,
            base_url: Some("https://openrouter.ai/api/v1".into()),
            model: "maker/modelo".into(),
            name: None,
        };
        let after = set_llm(before, &router).unwrap();
        assert!(after.starts_with(before.trim_end()), "{after}");
        assert!(after.contains("# la tecla"));
        #[derive(Deserialize)]
        struct File {
            llm: LlmConfig,
            dictation: DictationConfig,
        }
        let file: File = toml::from_str(&after).unwrap();
        assert_eq!(file.llm.primary.model, "gemini-de-prueba");
        assert_eq!(file.dictation.llm.as_ref().unwrap().primary, router);
        assert_eq!(file.dictation.vocabulary, vec!["Zorzal"]);

        // Choosing again replaces it, drops what no longer applies and
        // keeps a fallback written by hand.
        let with_fallback = format!("{after}\n[dictation.llm.fallback]\nprovider = \"gemini\"\nmodel = \"respaldo\"\n");
        let gemini = Endpoint { provider: ProviderKind::Gemini, base_url: None, model: "gemini-de-prueba".into(), name: None };
        let again = set_llm(&with_fallback, &gemini).unwrap();
        let file: File = toml::from_str(&again).unwrap();
        let llm = file.dictation.llm.unwrap();
        assert_eq!(llm.primary, gemini);
        assert_eq!(llm.fallback.unwrap().model, "respaldo");
        assert!(!again.contains("openrouter"));

        // Written inline and with a name of its own: the fallback stays,
        // and so does the name while the provider is the same one.
        let inline = r#"[dictation]
llm = { provider = "openai_compatible", base_url = "https://openrouter.ai/api/v1/", model = "maker/viejo", name = "mi-router", fallback = { provider = "gemini", model = "respaldo" } }
"#;
        let other = Endpoint { model: "maker/nuevo".into(), ..router.clone() };
        let file: File = toml::from_str(&format!("[llm]\nprovider = \"gemini\"\nmodel = \"x\"\n{}", set_llm(inline, &other).unwrap())).unwrap();
        let llm = file.dictation.llm.unwrap();
        assert_eq!((llm.primary.model.as_str(), llm.primary.name.as_deref()), ("maker/nuevo", Some("mi-router")));
        assert_eq!(llm.fallback.unwrap().model, "respaldo");
        let moved = set_llm(inline, &gemini).unwrap();
        assert!(!moved.contains("mi-router") && moved.contains("respaldo"), "{moved}");

        // A file with no [dictation] at all, and one that is not TOML.
        let fresh = set_llm("whisper_language = \"es\"\n", &gemini).unwrap();
        assert!(fresh.contains("[dictation.llm]"), "{fresh}");
        assert!(set_llm("esto no es = = toml", &gemini).is_err());
    }
}
