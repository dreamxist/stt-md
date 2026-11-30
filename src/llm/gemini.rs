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
struct Candidate {
    content: Option<CandidateContent>,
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
}

/// Same contract as `ollama::generate_json`: the prompt in, the model's JSON
/// text out.
pub fn generate_json(prompt: &str, model: &str) -> Result<String> {
    generate(prompt, model, Some("application/json"), Duration::from_secs(300))
}

/// Plain text out, for the dictation cleanup. `timeout` is short there:
/// someone is waiting for the text with the cursor in a field.
pub fn generate_text(prompt: &str, model: &str, timeout: Duration) -> Result<String> {
    generate(prompt, model, None, timeout)
}

fn generate(prompt: &str, model: &str, mime: Option<&'static str>, timeout: Duration) -> Result<String> {
    let key = crate::api_key::gemini_key()
        .context("no Gemini key: add one from the stt-md menu or set GEMINI_API_KEY")?;
    let client = reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()?;
    let body = Request {
        contents: [Content { parts: [Part { text: prompt }] }],
        generation_config: GenerationConfig {
            response_mime_type: mime,
            temperature: 0.2,
        },
    };
    let url = format!("{BASE_URL}/{model}:generateContent");
    let resp = client
        .post(&url)
        .header("x-goog-api-key", key)
        .json(&body)
        .send()
        .with_context(|| format!("failed to POST {url}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let txt = resp.text().unwrap_or_default();
        anyhow::bail!("gemini returned {status}: {txt}");
    }
    let parsed: Response = resp.json()?;
    if let Some(u) = &parsed.usage_metadata {
        crate::usage::record(
            model,
            u.prompt_token_count,
            u.candidates_token_count + u.thoughts_token_count,
        );
    }
    let text: String = parsed
        .candidates
        .into_iter()
        .next()
        .and_then(|c| c.content)
        .map(|c| c.parts.into_iter().map(|p| p.text).collect())
        .unwrap_or_default();
    anyhow::ensure!(!text.is_empty(), "gemini returned no text");
    Ok(text)
}
