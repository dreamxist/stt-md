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
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<Reasoning>,
}

/// OpenRouter's `reasoning` parameter. Other providers are never sent it:
/// several answer 400 to a field they do not know.
#[derive(Debug, Serialize, PartialEq)]
struct Reasoning {
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'static str>,
    exclude: bool,
}

/// What a request says about the model thinking before it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thinking {
    /// Nothing: the provider's default. Summaries, where a minute is fine.
    Default,
    /// No reasoning at all, for a dictation someone is waiting on.
    Off,
    /// The model cannot answer without reasoning; at least keep it out of
    /// the answer.
    Hidden,
}

/// Whether this provider takes the `reasoning` parameter.
pub fn takes_reasoning(base_url: &str) -> bool {
    super::provider::provider_name(base_url) == "openrouter.ai"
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
pub fn request<'a>(model: &'a str, prompt: &'a str, json: bool, thinking: Thinking) -> Request<'a> {
    Request {
        model,
        messages: [Message { role: "user", content: prompt }],
        stream: false,
        response_format: json.then_some(ResponseFormat { r#type: "json_object" }),
        reasoning: match thinking {
            Thinking::Default => None,
            Thinking::Off => Some(Reasoning { effort: Some("none"), exclude: true }),
            Thinking::Hidden => Some(Reasoning { effort: None, exclude: true }),
        },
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
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Usage {
    completion_tokens_details: Option<TokenDetails>,
}

#[derive(Deserialize)]
struct TokenDetails {
    #[serde(default)]
    reasoning_tokens: Option<u64>,
}

/// A model's answer, and whether it reasoned before giving it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub text: String,
    /// The provider billed reasoning tokens, or sent reasoning along with
    /// the answer: this model thinks first, which a dictation waits for.
    pub reasoned: bool,
    /// What the request said about thinking: "off", "hidden", a Gemini
    /// level, or "default" when nothing was asked.
    pub thinking: &'static str,
}

impl Thinking {
    pub fn word(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "off",
            Self::Hidden => "hidden",
        }
    }
}

#[derive(Deserialize)]
struct Choice {
    message: Option<ChoiceMessage>,
}

#[derive(Deserialize)]
struct ChoiceMessage {
    content: Option<Content>,
    // Where providers put the thinking. Only looked at to know there was
    // some; it is never part of the answer.
    reasoning: Option<serde_json::Value>,
    reasoning_content: Option<serde_json::Value>,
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
    r#type: String,
    #[serde(default)]
    text: String,
}

/// Tags models wrap their thinking in when it comes inside the answer.
const THINKING_TAGS: [&str; 4] = ["think", "thinking", "reasoning", "thought"];

/// The answer without the model's thinking: `<think>…</think>` blocks and
/// the like are cut out. A block that never closes takes the rest of the
/// text with it, and a closing tag with no opening one takes everything
/// before it, since both mean the thinking ran into the answer.
pub fn strip_thinking(text: &str) -> String {
    let mut out = text.to_string();
    for tag in THINKING_TAGS {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        loop {
            // ASCII lowercasing keeps every byte offset where it was.
            let lower = out.to_ascii_lowercase();
            match (lower.find(&open), lower.find(&close)) {
                (Some(start), Some(end)) if start < end => out.replace_range(start..end + close.len(), ""),
                (Some(start), None) => out.truncate(start),
                (_, Some(end)) => out.replace_range(..end + close.len(), ""),
                (None, None) => break,
            }
        }
    }
    out.trim().to_string()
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
    parse_answer(body).map(|answer| answer.text)
}

/// The model's text, with any thinking taken out, and whether it reasoned.
pub fn parse_answer(body: &str) -> Result<Answer> {
    parse_answer_as(body, false)
}

/// With `json` the text is left as it came: a JSON document may well quote
/// a tag, and whoever reads it takes the object out of what surrounds it.
fn parse_answer_as(body: &str, json: bool) -> Result<Answer> {
    let response: Response = serde_json::from_str(body).context("the provider's answer is not chat-completions JSON")?;
    if let Some(error) = &response.error {
        anyhow::bail!("the provider answered with an error: {}", error_message(error));
    }
    let billed = response
        .usage
        .and_then(|u| u.completion_tokens_details)
        .and_then(|d| d.reasoning_tokens)
        .is_some_and(|tokens| tokens > 0);
    let message = response.choices.into_iter().next().and_then(|c| c.message);
    let said = |v: &Option<serde_json::Value>| v.as_ref().is_some_and(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()));
    let sent = message.as_ref().is_some_and(|m| said(&m.reasoning) || said(&m.reasoning_content));
    let whole = match message.and_then(|m| m.content) {
        Some(Content::Text(text)) => text,
        Some(Content::Parts(parts)) => parts
            .into_iter()
            .filter(|p| !THINKING_TAGS.contains(&p.r#type.as_str()))
            .map(|p| p.text)
            .collect(),
        None => String::new(),
    };
    let text = if json { whole.trim().to_string() } else { strip_thinking(&whole) };
    let tagged = text.len() != whole.trim().len();
    let reasoned = billed || sent || tagged;
    anyhow::ensure!(
        !text.is_empty(),
        if reasoned { "the provider returned only reasoning, no answer" } else { "the provider returned no text" }
    );
    Ok(Answer { text, reasoned, thinking: Thinking::Default.word() })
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
    chat_with(base_url, key, model, prompt, json, Thinking::Default, timeout).map(|answer| answer.text)
}

/// Models that answered 400 to "no reasoning": they are asked with the
/// reasoning hidden from then on, instead of paying for the refusal on
/// every dictation.
static MUST_REASON: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Whether this model has refused to answer without reasoning since launch.
pub fn must_reason(model: &str) -> bool {
    MUST_REASON.lock().map(|models| models.iter().any(|m| m == model)).unwrap_or(false)
}

/// Models seen to reason before an answer even though they were asked not
/// to, or could not be asked: the window warns that they are slow.
static REASONED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn remember_reasoned(model: &str) {
    if let Ok(mut models) = REASONED.lock()
        && !models.iter().any(|m| m == model)
    {
        models.push(model.to_string());
    }
}

/// Whether this model has been seen reasoning since launch. A refusal of
/// "no reasoning" alone does not count: a model that never reasons may
/// refuse the parameter too.
pub fn seen_reasoning(model: &str) -> bool {
    REASONED.lock().map(|models| models.iter().any(|m| m == model)).unwrap_or(false)
}

/// [`chat`], saying what to do about reasoning. The request only carries
/// that where the provider understands it; everywhere the thinking is
/// taken out of the answer.
pub fn chat_with(
    base_url: &str,
    key: Option<&str>,
    model: &str,
    prompt: &str,
    json: bool,
    thinking: Thinking,
    timeout: Duration,
) -> Result<Answer> {
    let client = reqwest::blocking::Client::builder().timeout(timeout).build()?;
    let url = endpoint(base_url);
    let send = |json: bool, thinking: Thinking| -> Result<(reqwest::StatusCode, String)> {
        let mut call = client.post(&url).json(&request(model, prompt, json, thinking));
        if let Some(key) = key {
            call = call.bearer_auth(key);
        }
        let resp = call.send().with_context(|| format!("failed to POST {url}"))?;
        let status = resp.status();
        Ok((status, resp.text().unwrap_or_default()))
    };
    let mut thinking = match thinking {
        _ if !takes_reasoning(base_url) => Thinking::Default,
        Thinking::Off if must_reason(model) => Thinking::Hidden,
        other => other,
    };
    let (mut status, mut body) = send(json, thinking)?;
    if thinking == Thinking::Off && status == reqwest::StatusCode::BAD_REQUEST {
        // A model whose reasoning cannot be turned off rejects the request.
        thinking = Thinking::Hidden;
        (status, body) = send(json, thinking)?;
        if status.is_success()
            && let Ok(mut models) = MUST_REASON.lock()
        {
            models.push(model.to_string());
        }
    }
    if json && status == reqwest::StatusCode::BAD_REQUEST {
        (status, body) = send(false, thinking)?;
    }
    anyhow::ensure!(status.is_success(), "{}", failure(status, &body));
    let answer = Answer { thinking: thinking.word(), ..parse_answer_as(&body, json)? };
    if answer.reasoned && thinking != Thinking::Default {
        remember_reasoned(model);
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_one_user_message() {
        let body = serde_json::to_value(request("proveedor/modelo", "Limpia esto.", false, Thinking::Default)).unwrap();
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
        let body = serde_json::to_value(request("m", "Resume.", true, Thinking::Default)).unwrap();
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

    #[test]
    fn a_dictation_asks_openrouter_for_no_reasoning() {
        let off = serde_json::to_value(request("m", "p", false, Thinking::Off)).unwrap();
        assert_eq!(off["reasoning"], serde_json::json!({ "effort": "none", "exclude": true }));
        // A model that must reason: nothing about effort, only keep it out.
        let hidden = serde_json::to_value(request("m", "p", false, Thinking::Hidden)).unwrap();
        assert_eq!(hidden["reasoning"], serde_json::json!({ "exclude": true }));
        let default = serde_json::to_value(request("m", "p", false, Thinking::Default)).unwrap();
        assert!(default.get("reasoning").is_none());
        assert!(takes_reasoning("https://openrouter.ai/api/v1/"));
        assert!(!takes_reasoning("https://api.openai.com/v1"));
        assert!(!takes_reasoning("http://localhost:11434/v1"));
    }

    #[test]
    fn thinking_inside_the_answer_is_cut_out() {
        assert_eq!(strip_thinking("<think>\nEl usuario quiere…\n</think>\n\nHola, ¿cómo estás?"), "Hola, ¿cómo estás?");
        assert_eq!(strip_thinking("Hola. <THINKING>mmm</THINKING>Chao."), "Hola. Chao.");
        assert_eq!(strip_thinking("<think>a</think>uno <think>b</think>dos"), "uno dos");
        // The opening tag was lost, or the block never closed.
        assert_eq!(strip_thinking("pensando en voz alta</think>\nListo."), "Listo.");
        assert_eq!(strip_thinking("Listo.\n<reasoning>y ahora que lo pienso"), "Listo.");
        assert_eq!(strip_thinking("<think>solo pensó"), "");
        // Text that only talks about thinking is left alone, accents and all.
        assert_eq!(strip_thinking("  Pensé en <b>ñandú</b> y think tanks.  "), "Pensé en <b>ñandú</b> y think tanks.");
    }

    #[test]
    fn reasoning_beside_the_answer_is_never_the_answer() {
        let body = r#"{"choices":[{"message":{"role":"assistant","content":"Hola, mundo.",
            "reasoning":"El usuario dictó un saludo.","reasoning_details":[{"type":"reasoning.text","text":"…"}]}}],
            "usage":{"completion_tokens":40,"completion_tokens_details":{"reasoning_tokens":31}}}"#;
        assert_eq!(parse_answer(body).unwrap(), Answer { text: "Hola, mundo.".into(), reasoned: true, thinking: "default" });
        let other = r#"{"choices":[{"message":{"content":"Hola.","reasoning_content":"Veamos."}}]}"#;
        assert_eq!(parse_answer(other).unwrap(), Answer { text: "Hola.".into(), reasoned: true, thinking: "default" });
        let parts = r#"{"choices":[{"message":{"content":[{"type":"thinking","text":"Veamos."},{"type":"text","text":"Hola."}]}}]}"#;
        assert_eq!(parse_answer(parts).unwrap().text, "Hola.");
        let tagged = r#"{"choices":[{"message":{"content":"<think>Veamos.</think>Hola."}}]}"#;
        assert_eq!(parse_answer(tagged).unwrap(), Answer { text: "Hola.".into(), reasoned: true, thinking: "default" });
    }

    #[test]
    fn a_json_answer_that_quotes_a_tag_is_left_whole() {
        let body = r#"{"choices":[{"message":{"content":"{\"resumen\":\"Se habló de la etiqueta <think> del modelo.\"}"}}]}"#;
        let answer = parse_answer_as(body, true).unwrap();
        assert_eq!(answer.text, r#"{"resumen":"Se habló de la etiqueta <think> del modelo."}"#);
        assert!(!answer.reasoned);
    }

    #[test]
    fn an_answer_with_no_reasoning_says_so() {
        let body = r#"{"choices":[{"message":{"content":"Hola.","reasoning":null}}],
            "usage":{"completion_tokens_details":{"reasoning_tokens":0}}}"#;
        assert_eq!(parse_answer(body).unwrap(), Answer { text: "Hola.".into(), reasoned: false, thinking: "default" });
    }

    #[test]
    fn only_reasoning_is_an_error_not_a_paste() {
        let body = r#"{"choices":[{"message":{"content":"","reasoning":"Pensé hasta quedarme sin tokens."}}]}"#;
        let error = parse_answer(body).unwrap_err().to_string();
        assert!(error.contains("only reasoning"), "{error}");
        assert!(parse_answer(r#"{"choices":[{"message":{"content":"<think>sin cerrar"}}]}"#).is_err());
    }
}
