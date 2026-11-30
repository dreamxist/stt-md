//! One client for every OpenAI-compatible chat completions endpoint:
//! OpenRouter, OpenAI, xAI, DeepSeek, Anthropic's compatibility endpoint and
//! Ollama's `/v1`. Same contract as the other clients: prompt in, the model's
//! JSON text out.

use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub struct ChatRequest<'a> {
    pub model: &'a str,
    pub messages: [Message<'a>; 1],
    pub temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
}

#[derive(Serialize)]
pub struct Message<'a> {
    pub role: &'static str,
    pub content: &'a str,
}

#[derive(Serialize)]
pub struct ResponseFormat {
    #[serde(rename = "type")]
    pub kind: &'static str,
}

#[derive(Deserialize)]
struct ChatResponse {
    #[serde(default)]
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Option<AnswerMessage>,
}

#[derive(Deserialize)]
struct AnswerMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorDetail,
}

#[derive(Deserialize)]
struct ErrorDetail {
    #[serde(default)]
    message: String,
}

pub fn chat_url(base_url: &str) -> String {
    format!("{}/chat/completions", base_url.trim().trim_end_matches('/'))
}

/// JSON mode is asked for, but not every model behind OpenRouter accepts
/// it; `json_mode = false` is the retry without it.
pub fn build_request<'a>(model: &'a str, prompt: &'a str, json_mode: bool) -> ChatRequest<'a> {
    ChatRequest {
        model,
        messages: [Message { role: "user", content: prompt }],
        temperature: 0.2,
        response_format: json_mode.then_some(ResponseFormat { kind: "json_object" }),
    }
}

/// The text of the first choice, without the ```json fence some models put
/// around it even in JSON mode.
pub fn parse_response(body: &str) -> Result<String> {
    let resp: ChatResponse = serde_json::from_str(body).context("respuesta que no es JSON")?;
    let text = resp
        .choices
        .into_iter()
        .find_map(|c| c.message.and_then(|m| m.content))
        .map(|t| strip_fence(&t).to_string())
        .filter(|t| !t.is_empty())
        .context("respuesta sin texto")?;
    Ok(text)
}

fn strip_fence(text: &str) -> &str {
    let t = text.trim();
    let Some(inner) = t.strip_prefix("```") else {
        return t;
    };
    let inner = inner.strip_suffix("```").unwrap_or(inner);
    let inner = inner.strip_prefix("json").unwrap_or(inner);
    inner.trim()
}

/// What the endpoint said went wrong, for the log; never includes the key.
pub fn error_message(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<ErrorBody>(body)
        .map(|e| e.error.message)
        .unwrap_or_else(|_| body.chars().take(300).collect());
    format!("HTTP {status}: {}", detail.trim())
}

pub fn generate_json(base_url: &str, key: Option<&str>, model: &str, prompt: &str, timeout: Duration) -> Result<String> {
    let client = reqwest::blocking::Client::builder().timeout(timeout).build()?;
    let url = chat_url(base_url);
    let mut json_mode = true;
    loop {
        let mut req = client.post(&url).json(&build_request(model, prompt, json_mode));
        if let Some(key) = key {
            req = req.bearer_auth(key);
        }
        let resp = req.send().with_context(|| format!("failed to POST {url}"))?;
        let status = resp.status();
        let body = resp.text().unwrap_or_default();
        if status.is_success() {
            return parse_response(&body).with_context(|| format!("{model} en {url}"));
        }
        if status.as_u16() == 400 && json_mode {
            json_mode = false;
            continue;
        }
        anyhow::bail!("{model} en {url}: {}", error_message(status.as_u16(), &body));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_a_single_user_message_in_json_mode() {
        let mut v = serde_json::to_value(build_request("vendor/model-x", "hola", true)).unwrap();
        let t = v.as_object_mut().unwrap().remove("temperature").unwrap();
        assert!((t.as_f64().unwrap() - 0.2).abs() < 1e-6);
        assert_eq!(
            v,
            serde_json::json!({
                "model": "vendor/model-x",
                "messages": [{"role": "user", "content": "hola"}],
                "response_format": {"type": "json_object"}
            })
        );
        let plain = serde_json::to_value(build_request("m", "p", false)).unwrap();
        assert!(plain.get("response_format").is_none());
    }

    #[test]
    fn the_url_takes_the_base_with_or_without_a_slash() {
        assert_eq!(chat_url("https://openrouter.ai/api/v1"), "https://openrouter.ai/api/v1/chat/completions");
        assert_eq!(chat_url("http://localhost:11434/v1/ "), "http://localhost:11434/v1/chat/completions");
    }

    #[test]
    fn the_answer_is_the_first_choice_without_fences() {
        let body = r#"{"id":"x","choices":[{"index":0,"message":{"role":"assistant","content":"```json\n{\"texto\": \"Hola.\"}\n```"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3}}"#;
        assert_eq!(parse_response(body).unwrap(), r#"{"texto": "Hola."}"#);
        let plain = r#"{"choices":[{"message":{"content":" {\"a\":1} "}}]}"#;
        assert_eq!(parse_response(plain).unwrap(), r#"{"a":1}"#);
    }

    #[test]
    fn empty_or_broken_answers_are_errors() {
        assert!(parse_response(r#"{"choices":[]}"#).is_err());
        assert!(parse_response(r#"{"choices":[{"message":{"content":null}}]}"#).is_err());
        assert!(parse_response("<html>").is_err());
    }

    #[test]
    fn errors_quote_the_endpoint_message() {
        assert_eq!(error_message(401, r#"{"error":{"message":"Invalid API key","type":"auth"}}"#), "HTTP 401: Invalid API key");
        assert_eq!(error_message(502, "Bad gateway"), "HTTP 502: Bad gateway");
    }
}
