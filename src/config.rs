use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::dictation::settings::DictationConfig;
use crate::llm::provider::{Backend, LlmConfig};
use crate::paths;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OutputMode {
    /// Obsidian-flavored: scans vault for tags + wikilinks, writes to
    /// `<vault>/2-calendar/YYYY/MM/meetings/`, appends link to today's daily.
    #[default]
    Obsidian,
    /// Plain-Markdown mode: no vault scan, no wikilinks, no daily appender.
    /// Just dumps the summary `.md` into `output_dir`.
    Simple,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub output_mode: OutputMode,

    /// Used when `output_mode = "obsidian"`. Root of the Obsidian vault.
    /// Optional so a `simple`-mode config doesn't need to declare it.
    #[serde(default = "default_vault_root")]
    pub vault_root: PathBuf,

    /// Used when `output_mode = "simple"`. Flat directory where `.md` files land.
    #[serde(default = "default_output_dir")]
    pub output_dir: PathBuf,

    /// Obsidian mode: vault-relative folder where meeting notes land.
    /// Placeholders: {year}, {month}, {week} (ISO, 2 dígitos), {date} (YYYY-MM-DD).
    #[serde(default = "default_meetings_dir")]
    pub meetings_dir: String,

    /// Obsidian mode: vault-relative path of the daily note that gets the
    /// meeting link appended. Same placeholders as `meetings_dir`.
    #[serde(default = "default_daily_note")]
    pub daily_note: String,

    /// Obsidian mode: vault-relative folder whose subfolders are life/work
    /// areas (e.g. "areas" → areas/work/proyecto). When set, the LLM
    /// attributes each meeting to one area from that closed list and it's
    /// written as `area:` in the frontmatter. `None` disables it.
    #[serde(default)]
    pub areas_dir: Option<String>,

    /// Obsidian mode: vault-relative path to the daily-note template. When the
    /// daily doesn't exist yet, it's created from this template (supports
    /// `{{date:YYYY-MM-DD}}` and `{{date:dddd}}`) instead of a minimal stub.
    #[serde(default)]
    pub daily_template: Option<String>,

    /// Obsidian mode: commit each meeting note and its daily link in the
    /// vault's git repository and push them, as the iPhone app does. Off by
    /// default: not every vault is a git repo with a remote.
    #[serde(default)]
    pub vault_git: bool,

    /// Preferred summarizer, tried before `ollama_model`, e.g.
    /// "gemini-3.8-flash". Its API key is read from `GEMINI_API_KEY` or the
    /// login Keychain, never from this file. `None` summarizes locally only.
    #[serde(default)]
    pub summary_model: Option<String>,

    pub ollama_model: String,
    pub ollama_url: String,
    pub whisper_language: String,
    pub whisper_model_filename: String,

    /// Optional domain vocabulary fed to Whisper as initial prompt (helps it
    /// spell project names / jargon correctly). `None` uses a generic default.
    #[serde(default)]
    pub whisper_initial_prompt: Option<String>,

    /// Notify "¿Reunión en curso?" when a meeting app (Zoom, Teams, a browser
    /// running Meet, …) starts using the microphone while stt-md is idle.
    /// Whitelist-based, so dictation apps (superwhisper & friends) never
    /// trigger it. Needs macOS 14+; silently inactive on older systems.
    #[serde(default = "default_true")]
    pub meeting_reminder: bool,

    /// Override the built-in meeting-app whitelist. Entries are lowercase
    /// bundle-ID prefixes, e.g. ["us.zoom.xos", "com.google.chrome"].
    #[serde(default)]
    pub meeting_reminder_apps: Option<Vec<String>>,

    /// System-wide shortcut that starts and stops a recording from any app,
    /// e.g. "ctrl+alt+cmd+r" or "cmd+shift+F9". Empty disables it. Read at
    /// launch. Three modifiers by default: a global shortcut takes its keys
    /// away from every other app.
    #[serde(default = "default_hotkey")]
    pub hotkey: String,

    /// Stop on its own after this many minutes with no voice on either track:
    /// a forgotten Stop used to run for hours and delay the note until the
    /// hard cap. The note's duration ends at the last voice. 0 disables it.
    #[serde(default = "default_auto_stop_silence_min")]
    pub auto_stop_silence_min: u64,

    /// Delete recordings older than this many days; those still waiting to
    /// become a note are never touched. `None` keeps them forever (an hour of
    /// meeting is about 500 MB).
    #[serde(default)]
    pub keep_recordings_days: Option<u32>,

    /// While recording with the app window closed, show a small floating
    /// pill with the timer, the input level and a stop button.
    #[serde(default)]
    pub recording_pill: bool,

    /// The model that summarizes meetings and cleans dictations, at any
    /// provider, with one optional fallback. When absent, `summary_model`,
    /// `ollama_model` and `ollama_url` decide, as before. API keys are never
    /// here: they live in the Keychain, one per provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llm: Option<LlmConfig>,

    /// System-wide dictation. A table, like `llm`, so both stay the last
    /// fields: TOML wants tables after every plain value.
    #[serde(default)]
    pub dictation: DictationConfig,
}

fn default_true() -> bool {
    true
}

fn default_hotkey() -> String {
    // The Windows key belongs to the system's own shortcuts there.
    if cfg!(target_os = "macos") { "ctrl+alt+cmd+r" } else { "ctrl+alt+shift+r" }.to_string()
}

/// The model a new install transcribes with. On the Mac the full turbo,
/// which Metal runs fast; elsewhere whisper runs on the CPU, and the
/// quantized one is a third of the size and of the time for nearly the same
/// text.
fn default_whisper_model() -> String {
    if cfg!(target_os = "macos") { "ggml-large-v3-turbo.bin" } else { "ggml-large-v3-turbo-q5_0.bin" }.to_string()
}

fn default_auto_stop_silence_min() -> u64 {
    15
}

fn default_output_dir() -> PathBuf {
    dirs::document_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("stt-md-notes")
}

fn default_meetings_dir() -> String {
    "2-calendar/{year}/{month}/meetings".to_string()
}

fn default_daily_note() -> String {
    "2-calendar/{year}/{month}/{date}.md".to_string()
}

fn default_vault_root() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("/"))
        .join("Documents")
        .join("Obsidian")
        .join("vault")
}

impl Default for Config {
    fn default() -> Self {
        Self {
            // New installs default to `simple` so the app works without Obsidian.
            // Existing config files without an `output_mode` field fall back to
            // `obsidian` via OutputMode::default() (backward-compat).
            output_mode: OutputMode::Simple,
            vault_root: default_vault_root(),
            output_dir: default_output_dir(),
            meetings_dir: default_meetings_dir(),
            daily_note: default_daily_note(),
            areas_dir: None,
            daily_template: None,
            vault_git: false,
            summary_model: None,
            ollama_model: "qwen2.5:7b".to_string(),
            ollama_url: "http://localhost:11434".to_string(),
            whisper_language: "es".to_string(),
            whisper_model_filename: default_whisper_model(),
            whisper_initial_prompt: None,
            meeting_reminder: true,
            meeting_reminder_apps: None,
            hotkey: default_hotkey(),
            auto_stop_silence_min: default_auto_stop_silence_min(),
            keep_recordings_days: None,
            recording_pill: false,
            llm: None,
            dictation: DictationConfig::default(),
        }
    }
}

impl Config {
    /// Models to try for the summary, preferred first.
    ///
    /// With an `[llm]` table it is that model and its fallback, nothing
    /// else. Without one it is what it always was: Gemini when the config
    /// names a model or a key is saved, then the local Ollama model.
    pub fn summary_chain(&self) -> Vec<Backend> {
        self.summary_chain_given(crate::api_key::gemini_key().is_some())
    }

    fn summary_chain_given(&self, has_gemini_key: bool) -> Vec<Backend> {
        if let Some(llm) = &self.llm {
            return llm.chain();
        }
        let cloud = self.summary_model.clone().or_else(|| {
            has_gemini_key.then(|| crate::llm::gemini::DEFAULT_MODEL.to_string())
        });
        cloud
            .into_iter()
            .chain(std::iter::once(self.ollama_model.clone()))
            .map(|model| self.legacy_backend(model))
            .collect()
    }

    /// Before `[llm]`, the model's name said where it ran.
    fn legacy_backend(&self, model: String) -> Backend {
        if model.starts_with("gemini-") {
            Backend::Gemini { model }
        } else {
            Backend::Ollama { url: self.ollama_url.clone(), model }
        }
    }

    /// Models to try for the dictation cleanup. `[dictation.llm]` when it
    /// is there, and nothing else; otherwise the summary's, with
    /// `dictation.llm_model` in place of the first one's model when set.
    pub fn dictation_chain(&self) -> Vec<Backend> {
        self.dictation_chain_given(crate::api_key::gemini_key().is_some())
    }

    fn dictation_chain_given(&self, has_gemini_key: bool) -> Vec<Backend> {
        if let Some(llm) = &self.dictation.llm {
            return llm.chain();
        }
        let mut chain = self.summary_chain_given(has_gemini_key);
        if let Some(model) = self.dictation.llm_model.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            match (&self.llm, chain.first()) {
                (Some(_), Some(first)) => chain[0] = first.with_model(model),
                _ => {
                    let own = self.legacy_backend(model.to_string());
                    chain.retain(|b| *b != own);
                    chain.insert(0, own);
                }
            }
        }
        // Without `[llm]`, a Gemini model with no key can only fail, a
        // timeout at a time, before the local model gets its turn.
        if self.llm.is_none() && !has_gemini_key {
            chain.retain(|b| !matches!(b, Backend::Gemini { .. }));
        }
        chain
    }

    /// The whisper model for dictation: its own when the file is there, the
    /// meeting model otherwise, so dictation works before anything else is
    /// downloaded.
    pub fn dictation_whisper_model_path(&self) -> PathBuf {
        let own = paths::models_dir().join(&self.dictation.whisper_model_filename);
        match own.is_file() {
            true => own,
            false => self.whisper_model_path(),
        }
    }

    /// The dictation model that is configured but not on disk yet, which is
    /// why the meeting model is standing in for it. `None` when dictation is
    /// using its own.
    pub fn missing_dictation_model(&self) -> Option<String> {
        let name = &self.dictation.whisper_model_filename;
        let own = paths::models_dir().join(name);
        (!own.is_file() && *name != self.whisper_model_filename).then(|| name.clone())
    }

    /// Checks what a recording will need before one is made: the whisper
    /// model on disk and somewhere to write the note.
    pub fn validate(&self) -> Result<()> {
        let model_path = self.whisper_model_path();
        if !model_path.exists() {
            anyhow::bail!(
                "No se encontró el modelo Whisper en {}.\n\nAbre la app para que lo descargue, o descárgalo con:\ncurl -L -o \"{}\" {}",
                model_path.display(),
                model_path.display(),
                crate::model_download::url_for(&self.whisper_model_filename)
            );
        }
        self.validate_output()
    }

    /// The whisper model on disk, or `None` with the name to download.
    pub fn missing_model(&self) -> Option<&str> {
        (!self.whisper_model_path().is_file()).then_some(self.whisper_model_filename.as_str())
    }

    /// Somewhere to write the note. The app checks only this at launch: a
    /// missing model is downloaded, not a reason not to open.
    pub fn validate_output(&self) -> Result<()> {
        match self.output_mode {
            OutputMode::Obsidian => {
                if !self.vault_root.is_dir() {
                    anyhow::bail!(
                        "vault_root no existe: {}.\n\nCorrige la ruta en {} (o usa output_mode = \"simple\").",
                        self.vault_root.display(),
                        Self::config_path().display()
                    );
                }
            }
            OutputMode::Simple => {
                std::fs::create_dir_all(&self.output_dir).with_context(|| {
                    format!("no se pudo crear output_dir {}", self.output_dir.display())
                })?;
            }
        }
        Ok(())
    }

    /// Where notes land, for "show me the folder".
    pub fn notes_root(&self) -> &Path {
        match self.output_mode {
            OutputMode::Obsidian => &self.vault_root,
            OutputMode::Simple => &self.output_dir,
        }
    }

    pub fn config_path() -> PathBuf {
        paths::app_support_dir().join("config.toml")
    }

    /// Load from disk if present; otherwise create the default file and return it.
    pub fn load_or_init() -> Result<Self> {
        let path = Self::config_path();
        if path.exists() {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("no se pudo leer {}", path.display()))?;
            let cfg: Config = toml::from_str(&text)
                .with_context(|| format!("config inválida en {}", path.display()))?;
            return Ok(cfg.for_this_system());
        }
        let cfg = Config::default();
        cfg.write_to(&path)?;
        Ok(cfg.for_this_system())
    }

    /// What this system cannot do is off, whatever the file says: a config
    /// brought from a Mac keeps its dictation settings for when it goes back.
    fn for_this_system(mut self) -> Self {
        if !crate::dictation::SUPPORTED {
            self.dictation.enabled = false;
        }
        self
    }

    pub fn write_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)?;
        std::fs::write(path, text)?;
        Ok(())
    }

    pub fn whisper_model_path(&self) -> PathBuf {
        paths::models_dir().join(&self.whisper_model_filename)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models(chain: &[Backend]) -> Vec<&str> {
        chain.iter().map(Backend::model).collect()
    }

    #[test]
    fn summary_models_put_the_cloud_model_before_the_local_one() {
        let mut cfg = Config::default();
        assert_eq!(
            cfg.summary_chain_given(false),
            vec![Backend::Ollama { url: "http://localhost:11434".into(), model: "qwen2.5:7b".into() }]
        );
        cfg.summary_model = Some("gemini-3.8-flash".into());
        assert_eq!(models(&cfg.summary_chain_given(false)), vec!["gemini-3.8-flash", "qwen2.5:7b"]);
        assert_eq!(cfg.summary_chain_given(false)[0], Backend::Gemini { model: "gemini-3.8-flash".into() });
    }

    #[test]
    fn a_saved_gemini_key_is_enough_to_summarize_with_gemini() {
        let cfg = Config::default();
        assert_eq!(
            models(&cfg.summary_chain_given(true)),
            vec![crate::llm::gemini::DEFAULT_MODEL, "qwen2.5:7b"]
        );
    }

    #[test]
    fn the_llm_table_replaces_the_old_keys_for_summaries_and_dictation() {
        let cfg: Config = toml::from_str(
            r#"
summary_model = "gemini-3.8-flash"
ollama_model = "qwen2.5:7b"
ollama_url = "http://localhost:11434"
whisper_language = "es"
whisper_model_filename = "ggml-large-v3-turbo.bin"

[llm]
provider = "openai_compatible"
base_url = "https://openrouter.ai/api/v1"
model = "proveedor/modelo"

[llm.fallback]
provider = "openai_compatible"
base_url = "http://localhost:11434/v1"
model = "qwen2.5:7b"

[dictation]
llm_model = "proveedor/modelo-rapido"
"#,
        )
        .unwrap();
        let summary = cfg.summary_chain_given(true);
        assert_eq!(models(&summary), vec!["proveedor/modelo", "qwen2.5:7b"]);
        assert_eq!(summary[0].key_name(), Some("openrouter.ai"));
        assert_eq!(summary[1].key_name(), None);
        // Dictation: the same provider with its own model, same fallback.
        let dictation = cfg.dictation_chain_given(false);
        assert_eq!(models(&dictation), vec!["proveedor/modelo-rapido", "qwen2.5:7b"]);
        assert_eq!(dictation[0].key_name(), Some("openrouter.ai"));
        // And the table survives being written back.
        let back: Config = toml::from_str(&toml::to_string_pretty(&cfg).unwrap()).unwrap();
        assert_eq!(back.llm, cfg.llm);
    }

    #[test]
    fn dictation_llm_wins_over_llm_which_wins_over_the_old_keys() {
        const OLD: &str = r#"
summary_model = "gemini-de-reuniones"
ollama_model = "local-de-prueba"
ollama_url = "http://localhost:11434"
whisper_language = "es"
whisper_model_filename = "ggml-large-v3-turbo.bin"
"#;
        const LLM: &str = r#"
[llm]
provider = "gemini"
model = "gemini-de-llm"
"#;
        const DICTATION: &str = r#"
[dictation]
llm_model = "no-se-usa"

[dictation.llm]
provider = "openai_compatible"
base_url = "https://openrouter.ai/api/v1"
model = "maker/modelo-rapido"

[dictation.llm.fallback]
provider = "gemini"
model = "gemini-de-respaldo"
"#;
        let load = |parts: &[&str]| -> Config { toml::from_str(&parts.concat()).unwrap() };

        // Only the old keys: dictation follows them.
        let old = load(&[OLD]);
        assert_eq!(models(&old.dictation_chain_given(true)), vec!["gemini-de-reuniones", "local-de-prueba"]);

        // `[llm]` over the old keys, for both.
        let llm = load(&[OLD, LLM]);
        assert_eq!(models(&llm.dictation_chain_given(true)), vec!["gemini-de-llm"]);
        assert_eq!(models(&llm.summary_chain_given(true)), vec!["gemini-de-llm"]);

        // `[dictation.llm]` over `[llm]`, and over the old keys alone; it
        // carries its own model and fallback, with or without a Gemini key.
        for cfg in [load(&[OLD, LLM, DICTATION]), load(&[OLD, DICTATION])] {
            for has_key in [true, false] {
                let chain = cfg.dictation_chain_given(has_key);
                assert_eq!(models(&chain), vec!["maker/modelo-rapido", "gemini-de-respaldo"]);
                assert_eq!(chain[0].key_name(), Some("openrouter.ai"));
            }
        }

        // Meetings never read it.
        let both = load(&[OLD, LLM, DICTATION]);
        assert_eq!(models(&both.summary_chain_given(true)), vec!["gemini-de-llm"]);
        let legacy = load(&[OLD, DICTATION]);
        assert_eq!(models(&legacy.summary_chain_given(true)), vec!["gemini-de-reuniones", "local-de-prueba"]);

        // And it survives being written back.
        let back: Config = toml::from_str(&toml::to_string_pretty(&both).unwrap()).unwrap();
        assert_eq!(back.dictation.llm, both.dictation.llm);
        assert_eq!(back.llm, both.llm);
    }

    #[test]
    fn the_dictation_cleanup_tries_its_own_model_first_and_skips_gemini_without_a_key() {
        let mut cfg = Config::default();
        assert_eq!(models(&cfg.dictation_chain_given(false)), vec!["qwen2.5:7b"]);
        assert_eq!(
            models(&cfg.dictation_chain_given(true)),
            vec![crate::llm::gemini::DEFAULT_MODEL, "qwen2.5:7b"]
        );
        cfg.dictation.llm_model = Some("gemini-rapido".into());
        cfg.summary_model = Some("gemini-3.8-flash".into());
        assert_eq!(
            models(&cfg.dictation_chain_given(true)),
            vec!["gemini-rapido", "gemini-3.8-flash", "qwen2.5:7b"]
        );
        assert_eq!(models(&cfg.dictation_chain_given(false)), vec!["qwen2.5:7b"]);
        // Named twice, tried once.
        cfg.dictation.llm_model = Some("qwen2.5:7b".into());
        assert_eq!(models(&cfg.dictation_chain_given(false)), vec!["qwen2.5:7b"]);
    }

    #[test]
    fn a_config_written_before_the_new_settings_gets_their_defaults() {
        let cfg: Config = toml::from_str(
            r#"
ollama_model = "qwen2.5:7b"
ollama_url = "http://localhost:11434"
whisper_language = "es"
whisper_model_filename = "ggml-large-v3-turbo.bin"
"#,
        )
        .unwrap();
        assert_eq!(cfg.hotkey, default_hotkey());
        assert_eq!(cfg.auto_stop_silence_min, 15);
        assert_eq!(cfg.keep_recordings_days, None);
        assert!(!cfg.recording_pill);
        assert_eq!(cfg.dictation, DictationConfig::default());
    }

    #[test]
    fn simple_mode_config_parses_without_vault_root() {
        // Exactly the README's simple-mode example: must not fail to parse.
        let cfg: Config = toml::from_str(
            r#"
output_mode = "simple"
output_dir = "/tmp/stt-md-notes"
ollama_model = "qwen2.5:7b"
ollama_url = "http://localhost:11434"
whisper_language = "es"
whisper_model_filename = "ggml-large-v3-turbo.bin"
"#,
        )
        .expect("simple config without vault_root must parse");
        assert_eq!(cfg.output_mode, OutputMode::Simple);
    }

    #[test]
    fn legacy_config_without_output_mode_defaults_to_obsidian() {
        let cfg: Config = toml::from_str(
            r#"
vault_root = "/tmp/vault"
ollama_model = "qwen2.5:7b"
ollama_url = "http://localhost:11434"
whisper_language = "es"
whisper_model_filename = "ggml-large-v3-turbo.bin"
"#,
        )
        .unwrap();
        assert_eq!(cfg.output_mode, OutputMode::Obsidian);
        assert!(cfg.whisper_initial_prompt.is_none());
    }

    #[test]
    fn default_config_roundtrips_through_toml() {
        let cfg = Config::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.output_mode, cfg.output_mode);
        assert_eq!(back.whisper_language, cfg.whisper_language);
        assert_eq!(back.dictation, cfg.dictation);
    }
}
