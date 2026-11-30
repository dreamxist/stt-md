//! Vocabulary and replacements: what the owner already taught the other
//! dictation app, applied the same way to every dictation.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replacement {
    pub original: String,
    pub with: String,
}

/// Replace whole-word occurrences of each `original` with its `with`.
///
/// Matching ignores case so a word at the start of a sentence is still
/// found; when the match starts with a capital and the replacement starts
/// lowercase, the capital is kept, so a fix never breaks a sentence start.
/// Longer originals go first so "open ai studio" wins over "open ai".
pub fn apply_replacements(text: &str, replacements: &[Replacement]) -> String {
    let mut ordered: Vec<&Replacement> = replacements
        .iter()
        .filter(|r| !r.original.trim().is_empty())
        .collect();
    ordered.sort_by_key(|r| std::cmp::Reverse(r.original.chars().count()));

    let mut out: Vec<char> = text.chars().collect();
    for r in ordered {
        let needle: Vec<char> = r.original.trim().chars().collect();
        let mut i = 0;
        let mut result: Vec<char> = Vec::with_capacity(out.len());
        while i < out.len() {
            if matches_at(&out, i, &needle) {
                let matched = &out[i..i + needle.len()];
                result.extend(cased_like(matched, &r.with).chars());
                i += needle.len();
            } else {
                result.push(out[i]);
                i += 1;
            }
        }
        out = result;
    }
    out.into_iter().collect()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn matches_at(haystack: &[char], at: usize, needle: &[char]) -> bool {
    if needle.is_empty() || at + needle.len() > haystack.len() {
        return false;
    }
    if at > 0 && is_word_char(haystack[at - 1]) && is_word_char(needle[0]) {
        return false;
    }
    let end = at + needle.len();
    if end < haystack.len() && is_word_char(haystack[end]) && is_word_char(needle[needle.len() - 1]) {
        return false;
    }
    haystack[at..end]
        .iter()
        .zip(needle)
        .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
}

fn cased_like(matched: &[char], with: &str) -> String {
    let starts_upper = matched.first().is_some_and(|c| c.is_uppercase());
    let mut chars = with.chars();
    match chars.next() {
        Some(first) if starts_upper && first.is_lowercase() => {
            first.to_uppercase().chain(chars).collect()
        }
        _ => with.to_string(),
    }
}

/// The vocabulary as a line for whisper's initial prompt. whisper.cpp keeps
/// only the last ~224 tokens of the prompt, so the list is capped rather
/// than letting it push the language hint out.
pub fn vocabulary_prompt(base: &str, vocabulary: &[String]) -> String {
    const MAX_CHARS: usize = 600;
    let mut words = String::new();
    for w in vocabulary.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        if words.len() + w.len() + 2 > MAX_CHARS {
            break;
        }
        if !words.is_empty() {
            words.push_str(", ");
        }
        words.push_str(w);
    }
    if words.is_empty() {
        base.to_string()
    } else {
        format!("{base} Vocabulario: {words}.")
    }
}

/// The other app's `settings/settings.json`. Only these two fields are read;
/// everything else in the file is ignored.
#[derive(Debug, Default, Deserialize)]
pub struct SuperwhisperSettings {
    #[serde(default)]
    pub vocabulary: Vec<String>,
    #[serde(default)]
    pub replacements: Vec<SuperwhisperReplacement>,
}

#[derive(Debug, Deserialize)]
pub struct SuperwhisperReplacement {
    #[serde(default)]
    pub original: String,
    #[serde(default)]
    pub with: String,
}

pub fn parse_superwhisper(json: &str) -> anyhow::Result<SuperwhisperSettings> {
    Ok(serde_json::from_str(json)?)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Merged {
    pub vocabulary: Vec<String>,
    pub replacements: Vec<Replacement>,
    pub added_words: usize,
    pub added_replacements: usize,
}

/// Merge imported lists into the current ones without duplicates. Words are
/// compared ignoring case and surrounding spaces; a replacement whose
/// original is already there keeps the current target, so importing twice,
/// or after editing by hand, changes nothing.
pub fn merge(
    vocabulary: &[String],
    replacements: &[Replacement],
    imported: &SuperwhisperSettings,
) -> Merged {
    let key = |s: &str| s.trim().to_lowercase();
    let mut out = Merged {
        vocabulary: vocabulary.to_vec(),
        replacements: replacements.to_vec(),
        ..Default::default()
    };
    for w in &imported.vocabulary {
        let w = w.trim();
        if w.is_empty() || out.vocabulary.iter().any(|v| key(v) == key(w)) {
            continue;
        }
        out.vocabulary.push(w.to_string());
        out.added_words += 1;
    }
    for r in &imported.replacements {
        let original = r.original.trim();
        if original.is_empty() || out.replacements.iter().any(|x| key(&x.original) == key(original)) {
            continue;
        }
        out.replacements.push(Replacement { original: original.to_string(), with: r.with.clone() });
        out.added_replacements += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rep(o: &str, w: &str) -> Replacement {
        Replacement { original: o.into(), with: w.into() }
    }

    #[test]
    fn replacements_match_whole_words_only() {
        let r = [rep("zorbi", "Zorbix")];
        assert_eq!(apply_replacements("usa zorbi hoy", &r), "usa Zorbix hoy");
        assert_eq!(apply_replacements("zorbiano no", &r), "zorbiano no");
        assert_eq!(apply_replacements("el azorbi", &r), "el azorbi");
        assert_eq!(apply_replacements("zorbi, zorbi.", &r), "Zorbix, Zorbix.");
    }

    #[test]
    fn replacements_ignore_case_and_keep_a_sentence_capital() {
        let r = [rep("kua lab", "kualab"), rep("PLONK", "Plonk")];
        assert_eq!(apply_replacements("Kua Lab lo hizo", &r), "Kualab lo hizo");
        assert_eq!(apply_replacements("y kua lab también", &r), "y kualab también");
        assert_eq!(apply_replacements("plonk y Plonk", &r), "Plonk y Plonk");
    }

    #[test]
    fn longer_originals_win_and_accents_count_as_letters() {
        let r = [rep("tren", "TREN"), rep("tren nube", "TrenNube")];
        assert_eq!(apply_replacements("el tren nube y el tren", &r), "el TrenNube y el TREN");
        let r = [rep("cafe", "café")];
        assert_eq!(apply_replacements("cafeína y cafe", &r), "cafeína y café");
    }

    #[test]
    fn empty_originals_are_ignored() {
        assert_eq!(apply_replacements("hola", &[rep("  ", "x")]), "hola");
    }

    #[test]
    fn vocabulary_goes_after_the_base_prompt() {
        let v = vec!["Zorbix".to_string(), " ".to_string(), "Kualab".to_string()];
        assert_eq!(vocabulary_prompt("Hola.", &v), "Hola. Vocabulario: Zorbix, Kualab.");
        assert_eq!(vocabulary_prompt("Hola.", &[]), "Hola.");
        let long: Vec<String> = (0..500).map(|i| format!("palabra{i}")).collect();
        assert!(vocabulary_prompt("", &long).len() < 700);
    }

    #[test]
    fn superwhisper_settings_parse_and_ignore_other_fields() {
        let s = parse_superwhisper(
            r#"{"vocabulary":["Zorbix","Kualab"],"replacements":[{"id":"A1","original":"zorbi","with":"Zorbix"}],"other":{"x":1}}"#,
        )
        .unwrap();
        assert_eq!(s.vocabulary, vec!["Zorbix", "Kualab"]);
        assert_eq!(s.replacements[0].original, "zorbi");
        assert_eq!(s.replacements[0].with, "Zorbix");
        assert!(parse_superwhisper("{}").unwrap().vocabulary.is_empty());
        assert!(parse_superwhisper("not json").is_err());
    }

    #[test]
    fn merging_twice_adds_nothing_the_second_time() {
        let imported = parse_superwhisper(
            r#"{"vocabulary":["Zorbix"," kualab ","Plonk",""],"replacements":[{"id":"1","original":"zorbi","with":"Zorbix"},{"id":"2","original":"Tren Nube","with":"TrenNube"}]}"#,
        )
        .unwrap();
        let current_vocab = vec!["Kualab".to_string()];
        let current_reps = vec![rep("tren nube", "Tren-Nube")];
        let m = merge(&current_vocab, &current_reps, &imported);
        assert_eq!(m.vocabulary, vec!["Kualab", "Zorbix", "Plonk"]);
        assert_eq!(m.replacements, vec![rep("tren nube", "Tren-Nube"), rep("zorbi", "Zorbix")]);
        assert_eq!((m.added_words, m.added_replacements), (2, 1));

        let again = merge(&m.vocabulary, &m.replacements, &imported);
        assert_eq!((again.added_words, again.added_replacements), (0, 0));
        assert_eq!(again.vocabulary, m.vocabulary);
    }
}
