//! Fixed corrections applied to the text that is about to be pasted.

use super::settings::Replacement;

fn same_letter(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where `pattern` ends if it starts at `text[at]`, ignoring case.
fn match_end(text: &[char], at: usize, pattern: &[char]) -> Option<usize> {
    let end = at + pattern.len();
    let window = text.get(at..end)?;
    window.iter().zip(pattern).all(|(&t, &p)| same_letter(t, p)).then_some(end)
}

/// The replacement, written the way the matched text was: a phrase said at
/// the start of a sentence stays capitalized, one shouted stays in capitals.
/// Only when the rule itself is written in lowercase; a rule with capitals
/// of its own ("github" → "GitHub") is taken at its word.
fn cased(with: &str, matched: &[char], rule: &Replacement) -> String {
    let plain_rule = !rule.original.chars().any(char::is_uppercase) && !with.chars().any(char::is_uppercase);
    if !plain_rule {
        return with.to_string();
    }
    let letters: Vec<char> = matched.iter().copied().filter(|c| c.is_alphabetic()).collect();
    if letters.len() >= 2 && letters.iter().all(|c| c.is_uppercase()) {
        return with.to_uppercase();
    }
    if letters.first().is_some_and(|c| c.is_uppercase()) {
        let mut chars = with.chars();
        return match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        };
    }
    with.to_string()
}

/// Applies every rule in one pass over the text: whole words only, any
/// case, the longest rule first where two could start at the same place.
/// What a rule wrote is never matched again by another.
pub fn apply(text: &str, rules: &[Replacement]) -> String {
    let mut rules: Vec<(Vec<char>, &Replacement)> = rules
        .iter()
        .map(|r| (r.original.trim().chars().collect::<Vec<char>>(), r))
        .filter(|(pattern, _)| !pattern.is_empty())
        .collect();
    if rules.is_empty() {
        return text.to_string();
    }
    rules.sort_by_key(|(pattern, _)| std::cmp::Reverse(pattern.len()));

    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let starts_word = i == 0 || !is_word(chars[i - 1]) || !is_word(chars[i]);
        let hit = starts_word
            .then(|| {
                rules.iter().find_map(|(pattern, rule)| {
                    let end = match_end(&chars, i, pattern)?;
                    let ends_word = end == chars.len() || !is_word(chars[end]) || !is_word(chars[end - 1]);
                    ends_word.then_some((end, *rule))
                })
            })
            .flatten();
        match hit {
            Some((end, rule)) => {
                out.push_str(&cased(&rule.with, &chars[i..end], rule));
                i = end;
            }
            None => {
                out.push(chars[i]);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(original: &str, with: &str) -> Replacement {
        Replacement { original: original.to_string(), with: with.to_string() }
    }

    #[test]
    fn whole_words_only() {
        let rules = [rule("sorsal", "Zorzal")];
        assert_eq!(apply("abre sorsal y cierra", &rules), "abre Zorzal y cierra");
        assert_eq!(apply("sorsal.", &rules), "Zorzal.");
        assert_eq!(apply("(sorsal)", &rules), "(Zorzal)");
        // Inside a longer word it is another word.
        assert_eq!(apply("sorsales y resorsal", &rules), "sorsales y resorsal");
        assert_eq!(apply("sorsal_2", &rules), "sorsal_2");
    }

    #[test]
    fn any_case_matches() {
        let rules = [rule("quiltro app", "Quiltro")];
        assert_eq!(apply("Quiltro App anda lento", &rules), "Quiltro anda lento");
        assert_eq!(apply("la QUILTRO APP", &rules), "la Quiltro");
    }

    #[test]
    fn a_lowercase_rule_follows_the_case_of_what_was_said() {
        let rules = [rule("o sea que", "es decir"), rule("altiro", "al tiro")];
        assert_eq!(apply("lo veo altiro", &rules), "lo veo al tiro");
        assert_eq!(apply("Altiro lo veo", &rules), "Al tiro lo veo");
        assert_eq!(apply("ALTIRO", &rules), "AL TIRO");
        assert_eq!(apply("O sea que no", &rules), "Es decir no");
    }

    #[test]
    fn a_rule_with_capitals_is_written_as_given() {
        let rules = [rule("pe erre", "PR"), rule("Ñandú", "ñandú-cli")];
        assert_eq!(apply("Pe erre listo", &rules), "PR listo");
        assert_eq!(apply("usa ÑANDÚ", &rules), "usa ñandú-cli");
    }

    #[test]
    fn accents_and_punctuation_are_boundaries_like_any_other() {
        let rules = [rule("ñandu", "ñandú"), rule("c mas mas", "C++")];
        assert_eq!(apply("¿viste el ñandu?", &rules), "¿viste el ñandú?");
        assert_eq!(apply("en c mas mas, creo", &rules), "en C++, creo");
        // «ñ» is a letter: no match in the middle of «añandu».
        assert_eq!(apply("añandu", &rules), "añandu");
    }

    #[test]
    fn the_longest_rule_wins_and_output_is_not_matched_again() {
        let rules = [rule("gato", "perro"), rule("perro", "gato"), rule("gato montés", "puma")];
        assert_eq!(apply("un gato y un perro", &rules), "un perro y un gato");
        assert_eq!(apply("vi un gato montés", &rules), "vi un puma");
    }

    #[test]
    fn empty_rules_and_empty_text_are_left_alone() {
        assert_eq!(apply("", &[rule("a", "b")]), "");
        assert_eq!(apply("hola", &[]), "hola");
        assert_eq!(apply("hola", &[rule("  ", "x")]), "hola");
        // Deleting a word is a rule too.
        assert_eq!(apply("bueno, eh, vamos", &[rule("eh,", "")]), "bueno,  vamos");
    }
}
