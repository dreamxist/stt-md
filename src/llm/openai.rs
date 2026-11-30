//! One client for every provider that speaks OpenAI's chat-completions API:
//! OpenAI, OpenRouter, xAI, DeepSeek, Ollama's `/v1`, and Claude through
//! Anthropic's compatibility endpoint. Only the base URL, the key and the
//! model change.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Serialize, PartialEq)]
pub struct Request<'a> {
    model: &'a str,
    messages: [Message<'a>; 1],
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ResponseFormat>,
}

#[derive(Debug, Serialize, PartialEq)]
struct Message<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Debug, Serialize, PartialEq)]
struct ResponseFormat {
    r#type: &'static str,
}

/// No temperature on purpose: some models refuse any value but their
/// default, and a request every provider accepts is worth more here than a
/// slightly steadier answer.
pub fn request<'a>(model: &'a str, prompt: &'a str, json: bool) -> Request<'a> {
    Request {
        model,
        messages: [Message { role: "user", content: prompt }],
        stream: false,
        response_format: json.then_some(ResponseFormat { r#type: "json_object" }),
    }
}

/// "https://openrouter.ai/api/v1/" → ".../api/v1/chat/completions".
pub fn endpoint(base_url: &str) -> String {
    format!("{}/chat/completions", base_url.trim().trim_end_matches('/'))
}

#[derive(Deserialize)]
struct Response {
    #[serde(default)]
    choices: Vec<Choice>,
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Choice {
    message: Option<ChoiceMessage>,
}

#[derive(Deserialize)]
struct ChoiceMessage {
    content: Option<Content>,
}

/// Most providers answer with a string; some with a list of typed parts.
#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Text(String),
    Parts(Vec<Part>),
}

#[derive(Deserialize)]
struct Part {
    #[serde(default)]
    text: String,
}

fn error_message(error: &serde_json::Value) -> String {
    error
        .get("message")
        .and_then(|m| m.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| error.to_string())
}

/// The model's text out of a response body.
pub fn parse_response(body: &str) -> Result<String> {
    let response: Response = serde_json::from_str(body).context("the provider's answer is not chat-completions JSON")?;
    if let Some(error) = &response.error {
        anyhow::bail!("the provider answered with an error: {}", error_message(error));
    }
    let text = match response.choices.into_iter().next().and_then(|c| c.message).and_then(|m| m.content) {
        Some(Content::Text(text)) => text,
        Some(Content::Parts(parts)) => parts.into_iter().map(|p| p.text).collect(),
        None => String::new(),
    };
    anyhow::ensure!(!text.trim().is_empty(), "the provider returned no text");
    Ok(text)
}

/// What a failed request says, short enough for a log line and a dialog.
fn failure(status: reqwest::StatusCode, body: &str) -> String {
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").map(error_message))
        .unwrap_or_else(|| body.chars().take(300).collect());
    format!("{status}: {detail}")
}

/// Sends the prompt and returns the model's text. `key` is `None` for a
/// server on this machine. With `json`, the provider is asked for a JSON
/// object; one that does not know `response_format` is asked again without
/// it, since the prompt already demands JSON.
pub fn chat(
    base_url: &str,
    key: Option<&str>,
    model: &str,
    prompt: &str,
    json: bool,
    timeout: Duration,
) -> Result<String> {
    let client = reqwest::blocking::Client::builder().timeout(timeout).build()?;
    let url = endpoint(base_url);
    let send = |json: bool| -> Result<(reqwest::StatusCode, String)> {
        let mut call = client.post(&url).json(&request(model, prompt, json));
        if let Some(key) = key {
            call = call.bearer_auth(key);
        }
        let resp = call.send().with_context(|| format!("failed to POST {url}"))?;
        let status = resp.status();
        Ok((status, resp.text().unwrap_or_default()))
    };
    let (mut status, mut body) = send(json)?;
    if json && status == reqwest::StatusCode::BAD_REQUEST {
        (status, body) = send(false)?;
    }
    anyhow::ensure!(status.is_success(), "{}", failure(status, &body));
    parse_response(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_one_user_message() {
        let body = serde_json::to_value(request("proveedor/modelo", "Limpia esto.", false)).unwrap();
        assert_eq!(
            body,
            serde_json::json!({
                "model": "proveedor/modelo",
                "messages": [{ "role": "user", "content": "Limpia esto." }],
                "stream": false,
            })
        );
    }

    #[test]
    fn a_summary_asks_for_a_json_object() {
        let body = serde_json::to_value(request("m", "Resume.", true)).unwrap();
        assert_eq!(body["response_format"], serde_json::json!({ "type": "json_object" }));
        assert!(body.get("temperature").is_none());
    }

    #[test]
    fn the_endpoint_hangs_from_the_base_url() {
        assert_eq!(endpoint("https://openrouter.ai/api/v1"), "https://openrouter.ai/api/v1/chat/completions");
        assert_eq!(endpoint("https://api.openai.com/v1/"), "https://api.openai.com/v1/chat/completions");
        assert_eq!(endpoint(" http://localhost:11434/v1// "), "http://localhost:11434/v1/chat/completions");
    }

    #[test]
    fn the_text_is_the_first_choice() {
        let body = r#"{"id":"x","choices":[{"index":0,"message":{"role":"assistant","content":"Hola, ¿cómo estás?"},
            "finish_reason":"stop"},{"message":{"content":"otra"}}],"usage":{"total_tokens":12}}"#;
        assert_eq!(parse_response(body).unwrap(), "Hola, ¿cómo estás?");
    }

    #[test]
    fn content_in_parts_is_joined() {
        let body = r#"{"choices":[{"message":{"content":[{"type":"text","text":"Hola, "},{"type":"text","text":"mundo."}]}}]}"#;
        assert_eq!(parse_response(body).unwrap(), "Hola, mundo.");
    }

    #[test]
    fn an_answer_without_text_is_an_error() {
        for body in [
            r#"{"choices":[]}"#,
            r#"{"choices":[{"message":{"role":"assistant","content":null}}]}"#,
            r#"{"choices":[{"message":{"content":"  \n"}}]}"#,
            r#"{}"#,
        ] {
            assert!(parse_response(body).is_err(), "{body}");
        }
        assert!(parse_response("<html>502</html>").is_err());
    }

    #[test]
    fn an_error_body_says_what_the_provider_said() {
        let body = r#"{"error":{"message":"No such model: modelo","type":"invalid_request_error","code":404}}"#;
        let error = parse_response(body).unwrap_err().to_string();
        assert!(error.contains("No such model: modelo"), "{error}");
        assert_eq!(failure(reqwest::StatusCode::UNAUTHORIZED, body), "401 Unauthorized: No such model: modelo");
        // An error that is just a string, and a body that is not JSON.
        assert_eq!(failure(reqwest::StatusCode::BAD_GATEWAY, r#"{"error":"upstream"}"#), "502 Bad Gateway: \"upstream\"");
        assert_eq!(failure(reqwest::StatusCode::BAD_GATEWAY, "caído"), "502 Bad Gateway: caído");
    }
}
