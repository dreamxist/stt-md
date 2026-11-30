use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const DEFAULT_MODEL: &str = "gemini-3.8-flash";

const BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Request<'a> {
    contents: [Content<'a>; 1],
    generation_config: GenerationConfig,
}

#[derive(Serialize)]
struct Content<'a> {
    parts: [Part<'a>; 1],
}

#[derive(Serialize)]
struct Part<'a> {
    text: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GenerationConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    response_mime_type: Option<&'static str>,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking_config: Option<ThinkingConfig>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThinkingConfig {
    thinking_level: &'static str,
}

/// How much the model is asked to think before a dictation's cleanup.
/// Thinking cannot be switched off in Gemini 3; these are its lowest
/// levels, and which one a model takes depends on the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// "Little to no thinking". Not every model has it.
    Minimal,
    Low,
    /// The model takes no level at all: its own default.
    Default,
}

impl Level {
    /// The word for the log and the window.
    pub fn word(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Default => "default",
        }
    }

    fn next(self) -> Option<Self> {
        match self {
            Self::Minimal => Some(Self::Low),
            Self::Low => Some(Self::Default),
            Self::Default => None,
        }
    }
}

/// What a dictation asks for on top of the prompt: an answer soon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quick {
    pub level: Level,
    /// Ceiling for thinking and answer together, so a model that starts
    /// to ramble is cut off instead of waited for.
    pub max_output_tokens: u32,
}

/// The request body. `quick` is for dictation; a summary sends `None` and
/// goes out exactly as it always has.
fn body(prompt: &str, json: bool, quick: Option<Quick>) -> Request<'_> {
    Request {
        contents: [Content { parts: [Part { text: prompt }] }],
        generation_config: GenerationConfig {
            response_mime_type: json.then_some("application/json"),
            temperature: 0.2,
            max_output_tokens: quick.map(|q| q.max_output_tokens),
            thinking_config: quick.and_then(|q| {
                Some(ThinkingConfig {
                    thinking_level: match q.level {
                        Level::Minimal => "MINIMAL",
                        Level::Low => "LOW",
                        Level::Default => return None,
                    },
                })
            }),
        },
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Response {
    #[serde(default)]
    candidates: Vec<Candidate>,
    usage_metadata: Option<UsageMetadata>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UsageMetadata {
    #[serde(default)]
    prompt_token_count: u64,
    #[serde(default)]
    candidates_token_count: u64,
    #[serde(default)]
    thoughts_token_count: u64,
}

#[derive(Deserialize)]
struct CandidateContent {
    #[serde(default)]
    parts: Vec<CandidatePart>,
}

#[derive(Deserialize)]
struct CandidatePart {
    #[serde(default)]
    text: String,
    /// Set on the parts that are the model's thinking, when it sends them.
    #[serde(default)]
    thought: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    content: Option<CandidateContent>,
    finish_reason: Option<String>,
}

/// What came back: the text, and what it cost in thinking.
#[derive(Debug, PartialEq, Eq)]
pub struct Reply {
    pub text: String,
    pub thought_tokens: u64,
    pub prompt_tokens: u64,
    pub output_tokens: u64,
}

/// The answer out of a response body. Thought parts are never the answer,
/// and an answer cut off by the token ceiling is an error, not half a text.
fn parse(body: &str) -> Result<Reply> {
    let parsed: Response = serde_json::from_str(body).context("gemini's answer is not JSON")?;
    let usage = parsed.usage_metadata.unwrap_or_default();
    let candidate = parsed.candidates.into_iter().next();
    let cut_short = candidate.as_ref().and_then(|c| c.finish_reason.as_deref()) == Some("MAX_TOKENS");
    let text: String = candidate
        .and_then(|c| c.content)
        .map(|c| c.parts.into_iter().filter(|p| !p.thought).map(|p| p.text).collect())
        .unwrap_or_default();
    anyhow::ensure!(
        !cut_short,
        "gemini ran out of output tokens ({} of them thinking) before finishing",
        usage.thoughts_token_count
    );
    anyhow::ensure!(!text.is_empty(), "gemini returned no text");
    Ok(Reply {
        text,
        thought_tokens: usage.thoughts_token_count,
        prompt_tokens: usage.prompt_token_count,
        output_tokens: usage.candidates_token_count,
    })
}

fn post(prompt: &str, model: &str, json: bool, quick: Option<Quick>, timeout: Duration) -> Result<(reqwest::StatusCode, String)> {
    let key = crate::api_key::gemini_key()
        .context("no Gemini key: add one from the stt-md menu or set GEMINI_API_KEY")?;
    let client = reqwest::blocking::Client::builder().timeout(timeout).build()?;
    let url = format!("{BASE_URL}/{model}:generateContent");
    let resp = client
        .post(&url)
        .header("x-goog-api-key", key)
        .json(&body(prompt, json, quick))
        .send()
        .with_context(|| format!("failed to POST {url}"))?;
    let status = resp.status();
    Ok((status, resp.text().unwrap_or_default()))
}

fn finish(model: &str, status: reqwest::StatusCode, text: &str) -> Result<Reply> {
    anyhow::ensure!(status.is_success(), "gemini returned {status}: {text}");
    // Before the answer is judged: one cut off by the ceiling is billed too.
    if let Some(u) = serde_json::from_str::<Response>(text).ok().and_then(|r| r.usage_metadata) {
        crate::usage::record(model, u.prompt_token_count, u.candidates_token_count + u.thoughts_token_count);
    }
    parse(text)
}

/// The prompt in, the model's text out; with `json`, a JSON document.
pub fn generate(prompt: &str, model: &str, json: bool, timeout: Duration) -> Result<String> {
    let (status, text) = post(prompt, model, json, None, timeout)?;
    finish(model, status, &text).map(|reply| reply.text)
}

/// The lowest thinking level each model has been found to take, since
/// launch: a refused level is not asked for again on every dictation.
static LEVELS: std::sync::Mutex<Vec<(String, Level)>> = std::sync::Mutex::new(Vec::new());

fn known_level(model: &str) -> Level {
    let found = LEVELS.lock().ok().and_then(|levels| levels.iter().find(|(m, _)| m == model).map(|(_, l)| *l));
    found.unwrap_or(Level::Minimal)
}

fn remember_level(model: &str, level: Level) {
    if let Ok(mut levels) = LEVELS.lock() {
        levels.retain(|(m, _)| m != model);
        levels.push((model.to_string(), level));
    }
}

/// [`generate`] for a dictation: plain text, with the least thinking the
/// model accepts and a ceiling on the output. Returns the level it took.
/// A level the model refuses (400) is stepped down from: minimal, then
/// low, then whatever the model does by itself.
pub fn generate_quick(prompt: &str, model: &str, max_output_tokens: u32, timeout: Duration) -> Result<(Reply, Level)> {
    let mut level = known_level(model);
    loop {
        let (status, text) = post(prompt, model, false, Some(Quick { level, max_output_tokens }), timeout)?;
        match level.next() {
            Some(next) if status == reqwest::StatusCode::BAD_REQUEST => level = next,
            _ => {
                if status.is_success() {
                    remember_level(model, level);
                }
                return finish(model, status, &text).map(|reply| (reply, level));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_goes_out_as_it_always_has() {
        let sent = serde_json::to_value(body("Resume.", true, None)).unwrap();
        assert_eq!(
            sent,
            serde_json::json!({
                "contents": [{ "parts": [{ "text": "Resume." }] }],
                "generationConfig": { "responseMimeType": "application/json", "temperature": 0.2f32 },
            })
        );
    }

    #[test]
    fn a_dictation_asks_for_the_least_thinking_and_a_ceiling() {
        let quick = |level| Quick { level, max_output_tokens: 900 };
        let sent = serde_json::to_value(body("Limpia.", false, Some(quick(Level::Minimal)))).unwrap();
        assert_eq!(
            sent["generationConfig"],
            serde_json::json!({
                "temperature": 0.2f32,
                "maxOutputTokens": 900,
                "thinkingConfig": { "thinkingLevel": "MINIMAL" },
            })
        );
        let low = serde_json::to_value(body("Limpia.", false, Some(quick(Level::Low)))).unwrap();
        assert_eq!(low["generationConfig"]["thinkingConfig"], serde_json::json!({ "thinkingLevel": "LOW" }));
        // A model that takes no level still gets the ceiling.
        let none = serde_json::to_value(body("Limpia.", false, Some(quick(Level::Default)))).unwrap();
        assert_eq!(none["generationConfig"], serde_json::json!({ "temperature": 0.2f32, "maxOutputTokens": 900 }));
    }

    #[test]
    fn a_refused_level_steps_down_and_is_remembered() {
        assert_eq!(Level::Minimal.next(), Some(Level::Low));
        assert_eq!(Level::Low.next(), Some(Level::Default));
        assert_eq!(Level::Default.next(), None);
        assert_eq!(known_level("modelo-de-prueba-niveles"), Level::Minimal);
        remember_level("modelo-de-prueba-niveles", Level::Low);
        assert_eq!(known_level("modelo-de-prueba-niveles"), Level::Low);
        assert_eq!(known_level("otro-modelo-de-prueba"), Level::Minimal);
    }

    #[test]
    fn the_answer_leaves_the_thoughts_out_and_counts_them() {
        let body = r#"{"candidates":[{"content":{"parts":[{"text":"Veamos qué dijo.","thought":true},{"text":"Hola, mundo."}]},
            "finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":355,"candidatesTokenCount":6,"thoughtsTokenCount":48}}"#;
        assert_eq!(
            parse(body).unwrap(),
            Reply { text: "Hola, mundo.".into(), thought_tokens: 48, prompt_tokens: 355, output_tokens: 6 }
        );
        let plain = r#"{"candidates":[{"content":{"parts":[{"text":"Hola."}]}}]}"#;
        assert_eq!(parse(plain).unwrap().thought_tokens, 0);
    }

    #[test]
    fn an_answer_cut_off_by_the_ceiling_is_an_error() {
        let body = r#"{"candidates":[{"content":{"parts":[{"text":"Hola, mu"}]},"finishReason":"MAX_TOKENS"}],
            "usageMetadata":{"thoughtsTokenCount":880}}"#;
        let error = parse(body).unwrap_err().to_string();
        assert!(error.contains("880"), "{error}");
        assert!(parse(r#"{"candidates":[{"finishReason":"MAX_TOKENS"}]}"#).is_err());
        assert!(parse(r#"{"candidates":[]}"#).is_err());
    }
}
