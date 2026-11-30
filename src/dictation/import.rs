//! `stt-md import-superwhisper <settings.json>`: brings the vocabulary and
//! the replacements of a Superwhisper install into `config.toml`.
//!
//! The config is edited in place rather than written again from the parsed
//! settings, which would drop every comment in the file.

use anyhow::{Context, Result};
use serde::Deserialize;
use toml_edit::{Array, ArrayOfTables, Document, InlineTable, Item, Table, Value};

/// The two lists of Superwhisper's `settings/settings.json`.
#[derive(Debug, Default, Deserialize, PartialEq)]
pub struct Settings {
    #[serde(default)]
    pub vocabulary: Vec<String>,
    #[serde(default)]
    pub replacements: Vec<Rule>,
}

#[derive(Debug, Deserialize, PartialEq)]
pub struct Rule {
    pub original: String,
    pub with: String,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Merged {
    pub vocabulary_added: usize,
    pub vocabulary_known: usize,
    pub replacements_added: usize,
    pub replacements_known: usize,
}

pub fn parse(json: &str) -> Result<Settings> {
    serde_json::from_str(json).context("el archivo no es el settings.json de Superwhisper")
}

fn key(text: &str) -> String {
    text.trim().to_lowercase()
}

/// The `original` of every replacement already in the table, however the
/// file writes them: `[[dictation.replacements]]` or an inline array.
fn known_originals(item: Option<&Item>) -> Vec<String> {
    let original = |get: &dyn Fn(&str) -> Option<String>| get("original").map(|o| key(&o));
    match item {
        Some(Item::ArrayOfTables(tables)) => tables
            .iter()
            .filter_map(|t| original(&|k| t.get(k)?.as_str().map(str::to_string)))
            .collect(),
        Some(Item::Value(Value::Array(array))) => array
            .iter()
            .filter_map(|v| v.as_inline_table())
            .filter_map(|t| original(&|k| t.get(k)?.as_str().map(str::to_string)))
            .collect(),
        _ => Vec::new(),
    }
}

/// Adds to the `[dictation]` table of `config` what `settings` has and the
/// table does not. Words are compared without case; a replacement already
/// defined for the same `original` wins over the imported one.
pub fn merge(config: &str, settings: &Settings) -> Result<(String, Merged)> {
    let mut doc: Document = config.parse().context("config.toml no se pudo leer")?;
    let mut merged = Merged::default();
    if !doc.contains_key("dictation") {
        doc["dictation"] = Item::Table(Table::new());
    }
    let dictation = doc["dictation"].as_table_mut().context("«dictation» no es una tabla")?;

    if !dictation.contains_key("vocabulary") {
        dictation["vocabulary"] = Item::Value(Value::Array(Array::new()));
    }
    let vocabulary = dictation["vocabulary"].as_array_mut().context("«dictation.vocabulary» no es una lista")?;
    let mut known: Vec<String> = vocabulary.iter().filter_map(|v| v.as_str()).map(key).collect();
    for word in settings.vocabulary.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        if known.contains(&key(word)) {
            merged.vocabulary_known += 1;
        } else {
            known.push(key(word));
            vocabulary.push(word);
            merged.vocabulary_added += 1;
        }
    }

    let mut known = known_originals(dictation.get("replacements"));
    let mut fresh: Vec<&Rule> = Vec::new();
    for rule in settings.replacements.iter().filter(|r| !r.original.trim().is_empty()) {
        if known.contains(&key(&rule.original)) {
            merged.replacements_known += 1;
        } else {
            known.push(key(&rule.original));
            fresh.push(rule);
            merged.replacements_added += 1;
        }
    }
    if !fresh.is_empty() {
        match dictation.get_mut("replacements") {
            Some(Item::Value(Value::Array(array))) => {
                for rule in fresh {
                    let mut table = InlineTable::new();
                    table.insert("original", rule.original.trim().into());
                    table.insert("with", rule.with.as_str().into());
                    array.push(Value::InlineTable(table));
                }
            }
            existing => {
                let mut tables = match existing {
                    Some(Item::ArrayOfTables(tables)) => std::mem::take(tables),
                    Some(Item::None) | None => ArrayOfTables::new(),
                    Some(_) => anyhow::bail!("«dictation.replacements» no es una lista"),
                };
                for rule in fresh {
                    let mut table = Table::new();
                    table["original"] = toml_edit::value(rule.original.trim());
                    table["with"] = toml_edit::value(rule.with.as_str());
                    tables.push(table);
                }
                dictation["replacements"] = Item::ArrayOfTables(tables);
            }
        }
    }
    Ok((doc.to_string(), merged))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictation::settings::{DictationConfig, Replacement};

    const SETTINGS: &str = r#"{
        "appVersion": "9.9",
        "vocabulary": ["Zorzal", "ñandú-cli", " Quiltro "],
        "replacements": [
            {"id": "A1", "original": "sorsal", "with": "Zorzal"},
            {"id": "B2", "original": "pe erre", "with": "PR"}
        ],
        "modes": [{"key": "super"}]
    }"#;

    #[derive(Deserialize)]
    struct File {
        #[serde(default)]
        dictation: DictationConfig,
    }

    fn dictation(config: &str) -> DictationConfig {
        toml::from_str::<File>(config).unwrap().dictation
    }

    fn rule(original: &str, with: &str) -> Replacement {
        Replacement { original: original.into(), with: with.into() }
    }

    #[test]
    fn the_file_is_read_for_its_two_lists_only() {
        let settings = parse(SETTINGS).unwrap();
        assert_eq!(settings.vocabulary.len(), 3);
        assert_eq!(settings.replacements[1], Rule { original: "pe erre".into(), with: "PR".into() });
        assert_eq!(parse("{}").unwrap(), Settings::default());
        assert!(parse("[1, 2]").is_err());
        assert!(parse("no es json").is_err());
    }

    #[test]
    fn a_config_without_the_table_gets_one_and_keeps_its_comments() {
        let config = "# mis notas\nollama_model = \"modelo\" # local\nwhisper_language = \"es\"\n";
        let (out, merged) = merge(config, &parse(SETTINGS).unwrap()).unwrap();
        assert_eq!(
            merged,
            Merged { vocabulary_added: 3, vocabulary_known: 0, replacements_added: 2, replacements_known: 0 }
        );
        assert!(out.starts_with(config), "what was there is untouched:\n{out}");
        let cfg = dictation(&out);
        assert_eq!(cfg.vocabulary, vec!["Zorzal", "ñandú-cli", "Quiltro"]);
        assert_eq!(cfg.replacements, vec![rule("sorsal", "Zorzal"), rule("pe erre", "PR")]);
        // Everything else in the table is still the default.
        assert_eq!(cfg.tap_ms, DictationConfig::default().tap_ms);
    }

    #[test]
    fn what_is_already_there_is_not_added_twice() {
        let config = r#"
whisper_language = "es"

[dictation]
# la tecla
key = "right_cmd"
vocabulary = ["zorzal", "Chincol"]

[[dictation.replacements]]
original = "Sorsal"
with = "el Zorzal"
"#;
        let (out, merged) = merge(config, &parse(SETTINGS).unwrap()).unwrap();
        assert_eq!(
            merged,
            Merged { vocabulary_added: 2, vocabulary_known: 1, replacements_added: 1, replacements_known: 1 }
        );
        assert!(out.contains("# la tecla\nkey = \"right_cmd\""));
        let cfg = dictation(&out);
        assert_eq!(cfg.vocabulary, vec!["zorzal", "Chincol", "ñandú-cli", "Quiltro"]);
        // The rule already in the file wins.
        assert_eq!(cfg.replacements, vec![rule("Sorsal", "el Zorzal"), rule("pe erre", "PR")]);

        // Importing the same file again changes nothing.
        let (again, merged) = merge(&out, &parse(SETTINGS).unwrap()).unwrap();
        assert_eq!(again, out);
        assert_eq!((merged.vocabulary_added, merged.replacements_added), (0, 0));
        assert_eq!((merged.vocabulary_known, merged.replacements_known), (3, 2));
    }

    #[test]
    fn replacements_written_inline_stay_inline() {
        let config = "[dictation]\nreplacements = [{ original = \"sorsal\", with = \"Zorzal\" }]\n";
        let (out, merged) = merge(config, &parse(SETTINGS).unwrap()).unwrap();
        assert_eq!(merged.replacements_added, 1);
        assert!(!out.contains("[[dictation.replacements]]"));
        assert_eq!(dictation(&out).replacements, vec![rule("sorsal", "Zorzal"), rule("pe erre", "PR")]);
    }

    #[test]
    fn blanks_are_skipped_and_a_broken_config_is_an_error() {
        let settings = Settings {
            vocabulary: vec!["  ".into(), "Zorzal".into(), "ZORZAL".into()],
            replacements: vec![Rule { original: " ".into(), with: "x".into() }],
        };
        let (out, merged) = merge("", &settings).unwrap();
        assert_eq!(dictation(&out).vocabulary, vec!["Zorzal"]);
        assert_eq!((merged.vocabulary_added, merged.vocabulary_known, merged.replacements_added), (1, 1, 0));
        assert!(merge("dictation = 3\n", &settings).is_err());
        assert!(merge("esto no es toml = = =", &settings).is_err());
    }
}
