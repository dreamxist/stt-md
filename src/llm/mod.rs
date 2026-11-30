pub mod gemini;
pub mod ollama;
pub mod models;
pub mod openai;
pub mod prompts;
pub mod provider;

use std::time::Duration;

pub use provider::Backend;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::vault::scanner::VaultVocabulary;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionItem {
    #[serde(default)]
    pub who: Option<String>,
    pub task: String,
    #[serde(default)]
    pub deadline: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingSummary {
    pub title: String,
    pub summary_md: String,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub action_items: Vec<ActionItem>,
    #[serde(default)]
    pub people: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub project_wikilink: Option<String>,
    /// Vault area this meeting belongs to (e.g. "work/acmecorp"), chosen by
    /// the LLM from the closed list scanned from `areas_dir`. Obsidian mode only.
    #[serde(default)]
    pub area: Option<String>,
    /// Which model wrote the summary; set by `summarize_with_fallback`.
    #[serde(skip_deserializing)]
    pub model: Option<String>,
}

/// Summarize with each model in turn, and fall back to a transcript-only note.
///
/// `models` goes from preferred to last resort: a cloud model first, the local
/// one after it, so a meeting still gets a summary with no network or no
/// quota left. The last model is retried once, as before.
///
/// Never returns an error on purpose: losing a meeting because a local 7B model
/// emitted broken JSON is a worse outcome than a note without a summary.
pub fn summarize_with_fallback(prompt: &str, chain: &[Backend]) -> MeetingSummary {
    let answer = provider::first_answer(chain, 2, |backend| {
        summarize_once(prompt, backend).map_err(|e| format!("{e:#}"))
    });
    match answer {
        Ok((mut summary, backend)) => {
            summary.model = Some(backend.model().to_string());
            summary
        }
        Err(e) => MeetingSummary::unsummarized(&e),
    }
}

/// How long a summary may take: a long meeting on a local model is slow.
const SUMMARY_TIMEOUT: Duration = Duration::from_secs(600);

fn summarize_once(prompt: &str, backend: &Backend) -> anyhow::Result<MeetingSummary> {
    let raw = generate(backend, prompt, true, SUMMARY_TIMEOUT)?;
    serde_json::from_str(json_object(&raw))
        .map_err(|e| anyhow::anyhow!("{} returned invalid JSON: {e}\n--- raw ---\n{raw}", backend.model()))
}

/// The JSON object inside an answer. Providers that cannot be told to
/// answer in JSON only tend to wrap it in a code fence or a sentence.
fn json_object(raw: &str) -> &str {
    match (raw.find('{'), raw.rfind('}')) {
        (Some(start), Some(end)) if start < end => &raw[start..=end],
        _ => raw,
    }
}

/// Asks one model. `json` asks for a JSON object, for the summaries; plain
/// text is for the dictation cleanup.
pub fn generate(backend: &Backend, prompt: &str, json: bool, timeout: Duration) -> anyhow::Result<String> {
    match backend {
        Backend::Gemini { model } => gemini::generate(prompt, model, json, timeout),
        Backend::Ollama { url, model } => ollama::generate(prompt, model, url, json, timeout),
        Backend::OpenAi { base_url, model, .. } => {
            let key = key_of(backend)?;
            openai::chat(base_url, key.as_deref(), model, prompt, json, timeout)
        }
    }
}

/// The saved key of a backend that takes one; an error when it is missing.
fn key_of(backend: &Backend) -> anyhow::Result<Option<String>> {
    let key = backend.key_name().and_then(crate::api_key::key_for);
    anyhow::ensure!(
        key.is_some() || backend.key_name().is_none(),
        "no hay API key guardada para {}: agrégala desde la ventana de stt-md",
        backend.provider_label()
    );
    Ok(key)
}

/// Asks one model for the cleanup of a dictation: plain text, with no
/// reasoning where the provider can be told so (the least of it where it
/// cannot be switched off), a ceiling on the output where the provider
/// has one, and whatever thinking still came back taken out of the answer.
pub fn generate_quick(
    backend: &Backend,
    prompt: &str,
    max_output_tokens: u32,
    timeout: Duration,
) -> anyhow::Result<openai::Answer> {
    let text = match backend {
        Backend::OpenAi { base_url, model, .. } => {
            let key = key_of(backend)?;
            return openai::chat_with(base_url, key.as_deref(), model, prompt, false, openai::Thinking::Off, timeout);
        }
        Backend::Gemini { model } => {
            let (reply, level) = gemini::generate_quick(prompt, model, max_output_tokens, timeout)?;
            println!(
                "[stt-md] gemini dictation: llm={model} thinking={} tokens_in={} tokens_out={} tokens_thinking={} cap={max_output_tokens}",
                level.word(),
                reply.prompt_tokens,
                reply.output_tokens,
                reply.thought_tokens,
            );
            if reply.thought_tokens > 0 {
                openai::remember_reasoned(model);
            }
            let text = openai::strip_thinking(&reply.text);
            anyhow::ensure!(!text.is_empty(), "{model} returned only reasoning, no answer");
            return Ok(openai::Answer { text, reasoned: reply.thought_tokens > 0, thinking: level.word() });
        }
        Backend::Ollama { url, model } => ollama::generate(prompt, model, url, false, timeout)?,
    };
    // Local models are the ones that think inside the answer.
    let clean = openai::strip_thinking(&text);
    anyhow::ensure!(!clean.is_empty(), "{} returned only reasoning, no answer", backend.model());
    let reasoned = clean.len() != text.trim().len();
    if reasoned {
        openai::remember_reasoned(backend.model());
    }
    Ok(openai::Answer { reasoned, text: clean, thinking: "default" })
}

impl MeetingSummary {
    /// What to write when the summarizer fails.
    ///
    /// The transcript is the artifact worth keeping; the summary is a
    /// convenience on top of it. A local 7B model returns broken JSON every so
    /// often, and a meeting must not disappear over that — it cost one: the
    /// note was never written, the failure notification was swallowed by
    /// macOS, and the only trace left was two WAVs nobody knew to reprocess.
    pub fn unsummarized(reason: &str) -> Self {
        Self {
            title: "Reunión sin resumen".to_string(),
            summary_md: format!(
                "El resumen automático falló, así que esta nota trae la transcripción sola. \
                 Motivo: {reason}"
            ),
            decisions: Vec::new(),
            action_items: Vec::new(),
            people: Vec::new(),
            tags: Vec::new(),
            project_wikilink: None,
            area: None,
            model: None,
        }
    }


    /// Light cleanup for the simple-mode flow (no vault to enforce against).
    /// Just normalizes person names + drops invalid deadline strings, and
    /// caps the LLM's free-form tags to a sane lowercase kebab-case set.
    pub fn normalize_simple(&mut self, max_tags: usize) {
        for p in &mut self.people {
            *p = normalize_person_name(p);
        }
        self.people.retain(|p| !p.is_empty());
        self.people.sort();
        self.people.dedup();

        for item in &mut self.action_items {
            if let Some(d) = &item.deadline
                && !is_valid_iso_date(d)
            {
                item.deadline = None;
            }
            if let Some(who) = &item.who {
                let n = normalize_person_name(who);
                item.who = if n.is_empty() { None } else { Some(n) };
            }
        }

        self.tags = self
            .tags
            .iter()
            .map(|t| normalize_person_name(t))
            .filter(|t| !t.is_empty())
            .collect();
        self.tags.sort();
        self.tags.dedup();
        self.tags.truncate(max_tags);
        self.project_wikilink = None;
        self.area = None;
    }

    /// Drops people the transcript never names, and action items pinned on
    /// them.
    ///
    /// A 7B model fills `people` from the prompt's own examples when the
    /// meeting gives it nothing: a call where nobody said "Juan" came back with
    /// `juan` in the people list and owning an action item. A name that isn't
    /// in what was said can't be right, so it goes.
    pub fn enforce_grounding(&mut self, transcript: &str) {
        let said: HashSet<String> = transcript
            .split(|c: char| !c.is_alphanumeric())
            .map(normalize_person_name)
            .filter(|w| !w.is_empty())
            .collect();
        // The transcript's own speaker labels are words in it too.
        let named = |p: &str| {
            !matches!(p, "yo" | "ellos") && p.split('-').all(|part| said.contains(part))
        };
        self.people.retain(|p| named(p));
        for item in &mut self.action_items {
            if item.who.as_deref().is_some_and(|w| !named(w)) {
                item.who = None;
            }
        }
    }

    /// Keeps `area` only if it matches (case-insensitively) one of the vault's
    /// real areas; emits the canonical casing. Empty list disables the field.
    pub fn enforce_area(&mut self, areas: &[String]) {
        self.area = self.area.take().and_then(|a| {
            let wanted = a.trim().trim_matches('/').to_lowercase();
            areas
                .iter()
                .find(|x| x.to_lowercase() == wanted)
                .cloned()
        });
    }

    /// Drop hallucinated tags and wikilinks that don't actually exist in the vault.
    /// LLMs invent things; this is the cheap, deterministic safety net.
    pub fn enforce_vocab(&mut self, vocab: &VaultVocabulary) {
        // Case-insensitive match, but emit the vault's canonical casing so a
        // "Meeting" reply still maps to the existing "meeting" tag.
        let canonical_tags: HashMap<String, &String> = vocab
            .frontmatter_tags
            .iter()
            .chain(vocab.inline_tags.iter())
            .map(|t| (t.to_lowercase(), t))
            .collect();
        let mut seen = HashSet::new();
        self.tags = self
            .tags
            .iter()
            .filter_map(|t| canonical_tags.get(&t.to_lowercase()).map(|c| (*c).clone()))
            .filter(|t| seen.insert(t.clone()))
            .collect();
        if !self.tags.iter().any(|t| t == "meeting") {
            self.tags.push("meeting".to_string());
        }

        if let Some(link) = &self.project_wikilink {
            let cleaned = link.trim_start_matches("[[").trim_end_matches("]]");
            // Daily notes are valid link targets but never a meeting's project.
            if !vocab.wikilink_targets.contains(cleaned) || is_valid_iso_date(cleaned) {
                self.project_wikilink = None;
            }
        }

        // Normalize person names to ASCII kebab-case so wikilinks are clean.
        for p in &mut self.people {
            *p = normalize_person_name(p);
        }
        self.people.retain(|p| !p.is_empty());
        self.people.sort();
        self.people.dedup();

        // Validate deadlines: keep only YYYY-MM-DD; drop free text like "jueves próximo".
        for item in &mut self.action_items {
            if let Some(d) = &item.deadline
                && !is_valid_iso_date(d)
            {
                item.deadline = None;
            }
            if let Some(who) = &item.who {
                let n = normalize_person_name(who);
                item.who = if n.is_empty() { None } else { Some(n) };
            }
        }
    }
}

/// Names and tags share the vault's file-name shape: ASCII kebab-case.
fn normalize_person_name(s: &str) -> String {
    crate::vault::meeting_writer::slugify(s)
}

fn is_valid_iso_date(s: &str) -> bool {
    // Accept "YYYY-MM-DD" only.
    let bytes = s.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    bytes
        .iter()
        .enumerate()
        .all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn vocab(fm: &[&str], inline: &[&str], links: &[&str]) -> VaultVocabulary {
        VaultVocabulary {
            frontmatter_tags: fm.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>(),
            inline_tags: inline.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>(),
            wikilink_targets: links.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>(),
        }
    }

    fn summary() -> MeetingSummary {
        MeetingSummary {
            title: "t".into(),
            summary_md: "s".into(),
            decisions: vec![],
            action_items: vec![],
            people: vec![],
            tags: vec![],
            project_wikilink: None,
            area: None,
            model: None,
        }
    }

    #[test]
    fn enforce_area_matches_case_insensitive_and_drops_invented() {
        let areas = vec!["personal".to_string(), "work/acmecorp".to_string()];
        let mut s = summary();
        s.area = Some("Work/AcmeCorp".into());
        s.enforce_area(&areas);
        assert_eq!(s.area, Some("work/acmecorp".into()));

        s.area = Some("finanzas".into());
        s.enforce_area(&areas);
        assert_eq!(s.area, None);

        s.area = Some("/personal/".into());
        s.enforce_area(&areas);
        assert_eq!(s.area, Some("personal".into()));
    }

    #[test]
    fn normalize_person_name_kebabs() {
        assert_eq!(normalize_person_name("María González"), "maria-gonzalez");
        assert_eq!(normalize_person_name("  Ñoño  "), "nono");
        assert_eq!(normalize_person_name("@!#"), "");
    }

    #[test]
    fn iso_date_validation() {
        assert!(is_valid_iso_date("2026-07-11"));
        assert!(!is_valid_iso_date("jueves próximo"));
        assert!(!is_valid_iso_date("2026-7-11"));
        assert!(!is_valid_iso_date("2026-07-11T10:00"));
    }

    #[test]
    fn enforce_vocab_drops_hallucinated_and_canonicalizes_case() {
        let v = vocab(&["acme", "Roadmap"], &["standup"], &["acme"]);
        let mut s = summary();
        s.tags = vec![
            "Acme".into(),   // case-insensitive match → canonical "acme"
            "roadmap".into(),   // matches vault's "Roadmap"
            "invented".into(),  // hallucinated → dropped
            "acme".into(),   // duplicate after canonicalization → deduped
        ];
        s.project_wikilink = Some("[[no-existe]]".into());
        s.enforce_vocab(&v);
        assert_eq!(s.tags, vec!["acme", "Roadmap", "meeting"]);
        assert_eq!(s.project_wikilink, None);
    }

    #[test]
    fn a_dead_summarizer_still_yields_a_note() {
        // Port 1 refuses instantly: stands in for ollama down or babbling.
        let chain = [Backend::Ollama { url: "http://127.0.0.1:1".into(), model: "qwen2.5:7b".into() }];
        assert_eq!(json_object("```json\n{\"a\": {\"b\": 1}}\n```"), "{\"a\": {\"b\": 1}}");
        assert_eq!(json_object("sin llaves"), "sin llaves");
        let s = summarize_with_fallback("cualquier cosa", &chain);
        assert_eq!(s.title, "Reunión sin resumen");
        assert!(s.summary_md.contains("transcripción"), "{}", s.summary_md);
        assert!(s.decisions.is_empty() && s.action_items.is_empty() && s.people.is_empty());
    }

    #[test]
    fn enforce_vocab_drops_daily_note_as_project() {
        let v = vocab(&[], &[], &["acme", "2026-09-03"]);
        let mut s = summary();
        s.project_wikilink = Some("[[2026-09-03]]".into());
        s.enforce_vocab(&v);
        assert_eq!(s.project_wikilink, None);

        s.project_wikilink = Some("[[acme]]".into());
        s.enforce_vocab(&v);
        assert_eq!(s.project_wikilink.as_deref(), Some("[[acme]]"));
    }

    #[test]
    fn enforce_vocab_keeps_valid_wikilink_and_cleans_items() {
        let v = vocab(&[], &[], &["acme"]);
        let mut s = summary();
        s.project_wikilink = Some("[[acme]]".into());
        s.people = vec!["Juan Pérez".into(), "".into()];
        s.action_items = vec![ActionItem {
            who: Some("María".into()),
            task: "x".into(),
            deadline: Some("la próxima semana".into()),
        }];
        s.enforce_vocab(&v);
        assert_eq!(s.project_wikilink, Some("[[acme]]".into()));
        assert_eq!(s.people, vec!["juan-perez"]);
        assert_eq!(s.action_items[0].who, Some("maria".into()));
        assert_eq!(s.action_items[0].deadline, None);
    }

    #[test]
    fn enforce_grounding_drops_people_nobody_named() {
        let mut s = summary();
        s.people = vec!["juan".into(), "maria".into()];
        s.action_items = vec![
            ActionItem { who: Some("juan".into()), task: "a".into(), deadline: None },
            ActionItem { who: Some("maria".into()), task: "b".into(), deadline: None },
        ];
        s.people.push("ellos".into());
        s.enforce_grounding("[00:01] ellos: María, ¿me mandas la ficha?");
        assert_eq!(s.people, vec!["maria".to_string()]);
        assert_eq!(s.action_items[0].who, None);
        assert_eq!(s.action_items[1].who.as_deref(), Some("maria"));
    }

    #[test]
    fn normalize_simple_caps_and_sanitizes_tags() {
        let mut s = summary();
        s.tags = vec![
            "Diseño UX".into(),
            "planning".into(),
            "retro".into(),
            "standup".into(),
            "extra".into(),
        ];
        s.normalize_simple(4);
        assert_eq!(s.tags.len(), 4);
        assert!(s.tags.contains(&"diseno-ux".to_string()));
        assert_eq!(s.project_wikilink, None);
    }
}
