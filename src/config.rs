use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::dictation::settings::DictationConfig;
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

    /// System-wide dictation. A table, so it stays the last field: TOML
    /// wants a table after every plain value.
    #[serde(default)]
    pub dictation: DictationConfig,
}

fn default_true() -> bool {
    true
}

fn default_hotkey() -> String {
    "ctrl+alt+cmd+r".to_string()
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
            summary_model: None,
            ollama_model: "qwen2.5:7b".to_string(),
            ollama_url: "http://localhost:11434".to_string(),
            whisper_language: "es".to_string(),
            whisper_model_filename: "ggml-large-v3-turbo.bin".to_string(),
            whisper_initial_prompt: None,
            meeting_reminder: true,
            meeting_reminder_apps: None,
            hotkey: default_hotkey(),
            auto_stop_silence_min: default_auto_stop_silence_min(),
            keep_recordings_days: None,
            recording_pill: false,
            dictation: DictationConfig::default(),
        }
    }
}

impl Config {
    /// Models to try for the summary, preferred first. A saved Gemini key
    /// turns Gemini on even when the config doesn't name a model, so setting
    /// the key from the menu is all it takes.
    pub fn summary_models(&self) -> Vec<String> {
        self.summary_models_given(crate::api_key::gemini_key().is_some())
    }

    fn summary_models_given(&self, has_gemini_key: bool) -> Vec<String> {
        let cloud = self.summary_model.clone().or_else(|| {
            has_gemini_key.then(|| crate::llm::gemini::DEFAULT_MODEL.to_string())
        });
        cloud
            .into_iter()
            .chain(std::iter::once(self.ollama_model.clone()))
            .collect()
    }

    /// Models to try for the dictation cleanup, preferred first: the one
    /// named for dictation, then whatever summarizes meetings.
    pub fn dictation_models(&self) -> Vec<String> {
        self.dictation_models_given(crate::api_key::gemini_key().is_some())
    }

    fn dictation_models_given(&self, has_gemini_key: bool) -> Vec<String> {
        let mut models: Vec<String> = self.dictation.llm_model.clone().into_iter().collect();
        for model in self.summary_models_given(has_gemini_key) {
            if !models.contains(&model) {
                models.push(model);
            }
        }
        // Without a key a Gemini model can only fail, a second at a time.
        models.retain(|m| has_gemini_key || !m.starts_with("gemini-"));
        models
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

    /// Checks what a recording will need before one is made: the whisper
    /// model on disk and somewhere to write the note.
    pub fn validate(&self) -> Result<()> {
        let model_path = self.whisper_model_path();
        if !model_path.exists() {
            anyhow::bail!(
                "No se encontró el modelo Whisper en {}.\n\nDescárgalo con:\ncurl -L -o \"{}\" https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{}",
                model_path.display(),
                model_path.display(),
                self.whisper_model_filename
            );
        }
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
            return Ok(cfg);
        }
        let cfg = Config::default();
        cfg.write_to(&path)?;
        Ok(cfg)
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

    #[test]
    fn summary_models_put_the_cloud_model_before_the_local_one() {
        let mut cfg = Config::default();
        assert_eq!(cfg.summary_models_given(false), vec!["qwen2.5:7b"]);
        cfg.summary_model = Some("gemini-3.8-flash".into());
        assert_eq!(
            cfg.summary_models_given(false),
            vec!["gemini-3.8-flash", "qwen2.5:7b"]
        );
    }

    #[test]
    fn a_saved_gemini_key_is_enough_to_summarize_with_gemini() {
        let cfg = Config::default();
        assert_eq!(
            cfg.summary_models_given(true),
            vec![crate::llm::gemini::DEFAULT_MODEL, "qwen2.5:7b"]
        );
    }

    #[test]
    fn the_dictation_cleanup_tries_its_own_model_first_and_skips_gemini_without_a_key() {
        let mut cfg = Config::default();
        assert_eq!(cfg.dictation_models_given(false), vec!["qwen2.5:7b"]);
        assert_eq!(
            cfg.dictation_models_given(true),
            vec![crate::llm::gemini::DEFAULT_MODEL, "qwen2.5:7b"]
        );
        cfg.dictation.llm_model = Some("gemini-rapido".into());
        cfg.summary_model = Some("gemini-3.8-flash".into());
        assert_eq!(
            cfg.dictation_models_given(true),
            vec!["gemini-rapido", "gemini-3.8-flash", "qwen2.5:7b"]
        );
        assert_eq!(cfg.dictation_models_given(false), vec!["qwen2.5:7b"]);
        // Named twice, tried once.
        cfg.dictation.llm_model = Some("qwen2.5:7b".into());
        assert_eq!(cfg.dictation_models_given(false), vec!["qwen2.5:7b"]);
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
        assert_eq!(cfg.hotkey, "ctrl+alt+cmd+r");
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
