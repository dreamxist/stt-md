//! `stt-md import-superwhisper <settings.json>`: bring the other app's
//! vocabulary and replacements into `config.toml`, editing the file in place
//! so the owner's comments and layout survive.

use std::path::Path;

use anyhow::{Context, Result};
use toml_edit::{Array, ArrayOfTables, Document, Item, Table, value};

use super::settings::DictationConfig;
use super::text::{Merged, merge, parse_superwhisper};

#[derive(serde::Deserialize, Default)]
struct OnlyDictation {
    #[serde(default)]
    dictation: DictationConfig,
}

/// Merge `settings_json` into the TOML text and return the new text plus
/// what was added.
pub fn merge_into_toml(config_text: &str, settings_json: &str) -> Result<(String, Merged)> {
    let imported = parse_superwhisper(settings_json).context("settings.json no es válido")?;
    let current: OnlyDictation = toml::from_str(config_text).context("config.toml no es válido")?;
    let merged = merge(&current.dictation.vocabulary, &current.dictation.replacements, &imported);

    let mut doc: Document = config_text.parse().context("config.toml no es válido")?;
    if !doc.contains_key("dictation") {
        doc["dictation"] = Item::Table(Table::new());
    }
    let dictation = doc["dictation"]
        .as_table_mut()
        .context("`dictation` en config.toml tiene que ser una tabla")?;
    dictation["vocabulary"] = value(merged.vocabulary.iter().map(String::as_str).collect::<Array>());
    let mut replacements = ArrayOfTables::new();
    for r in &merged.replacements {
        let mut t = Table::new();
        t["original"] = value(r.original.as_str());
        t["with"] = value(r.with.as_str());
        replacements.push(t);
    }
    dictation["replacements"] = Item::ArrayOfTables(replacements);
    Ok((doc.to_string(), merged))
}

pub fn import_file(settings: &Path, config: &Path) -> Result<Merged> {
    let json = std::fs::read_to_string(settings)
        .with_context(|| format!("no se pudo leer {}", settings.display()))?;
    let text = std::fs::read_to_string(config).unwrap_or_default();
    let (new_text, merged) = merge_into_toml(&text, &json)?;
    if merged.added_words + merged.added_replacements > 0 {
        std::fs::write(config, new_text)
            .with_context(|| format!("no se pudo escribir {}", config.display()))?;
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &str = r#"{"vocabulary":["Zorbix","Kualab"],"replacements":[{"id":"x1","original":"zorbi","with":"Zorbix"}]}"#;

    #[test]
    fn importing_keeps_comments_and_other_settings() {
        let config = "# mi config\nwhisper_language = \"es\" # español\n\n[dictation]\nmode = \"voz\"\nvocabulary = [\"Kualab\"]\n";
        let (text, merged) = merge_into_toml(config, SETTINGS).unwrap();
        assert!(text.starts_with("# mi config\nwhisper_language = \"es\" # español\n"));
        assert!(text.contains("mode = \"voz\""));
        assert_eq!((merged.added_words, merged.added_replacements), (1, 1));
        let back: OnlyDictation = toml::from_str(&text).unwrap();
        assert_eq!(back.dictation.vocabulary, vec!["Kualab", "Zorbix"]);
        assert_eq!(back.dictation.replacements[0].original, "zorbi");
        assert_eq!(back.dictation.mode, "voz");
    }

    #[test]
    fn importing_into_a_config_without_a_dictation_block_creates_it() {
        let (text, _) = merge_into_toml("whisper_language = \"es\"\n", SETTINGS).unwrap();
        let back: OnlyDictation = toml::from_str(&text).unwrap();
        assert_eq!(back.dictation.vocabulary.len(), 2);
        assert_eq!(back.dictation.replacements.len(), 1);
        let (again, merged) = merge_into_toml(&text, SETTINGS).unwrap();
        assert_eq!((merged.added_words, merged.added_replacements), (0, 0));
        assert_eq!(again, text);
    }

    #[test]
    fn a_broken_settings_file_changes_nothing() {
        assert!(merge_into_toml("", "{nope").is_err());
    }
}
