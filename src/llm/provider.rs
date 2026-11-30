//! Which language model answers, and which one takes over when it does not.
//!
//! Two kinds are enough for every provider: Gemini's own API, and the
//! chat-completions API that OpenAI defined and that OpenRouter, xAI,
//! DeepSeek, Ollama (`/v1`) and Anthropic's compatibility endpoint all speak.

use serde::{Deserialize, Serialize};

pub const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Gemini,
    OpenaiCompatible,
}

/// One model at one provider, as `config.toml` names it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Endpoint {
    pub provider: ProviderKind,
    /// Only for `openai_compatible`: where its `/chat/completions` hangs,
    /// e.g. "https://openrouter.ai/api/v1". OpenAI's own when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    pub model: String,
    /// The name the API key is kept under in the Keychain. Left out, it is
    /// the host of `base_url`, so two models at one provider share a key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The `[llm]` table: a model, and optionally one more to fall back on.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LlmConfig {
    #[serde(flatten)]
    pub primary: Endpoint,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Endpoint>,
}

/// A model that can be asked, with everything needed to reach it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backend {
    Gemini { model: String },
    OpenAi { name: String, base_url: String, model: String },
    /// Ollama's native API, for configs written before `[llm]` existed.
    Ollama { url: String, model: String },
}

/// "openrouter.ai" from "https://openrouter.ai/api/v1": what a provider is
/// called when the config gives it no name.
pub fn provider_name(base_url: &str) -> String {
    let rest = base_url.trim().split_once("://").map_or(base_url.trim(), |(_, rest)| rest);
    let host = rest.split(['/', ':', '?']).next().unwrap_or_default();
    let name: String =
        host.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')).collect();
    if name.is_empty() { "openai-compatible".to_string() } else { name }
}

impl Endpoint {
    pub fn backend(&self) -> Backend {
        let model = self.model.trim().to_string();
        match self.provider {
            ProviderKind::Gemini => Backend::Gemini { model },
            ProviderKind::OpenaiCompatible => {
                let base_url = self
                    .base_url
                    .as_deref()
                    .map(|u| u.trim().trim_end_matches('/'))
                    .filter(|u| !u.is_empty())
                    .unwrap_or(OPENAI_BASE_URL)
                    .to_string();
                let name = self
                    .name
                    .as_deref()
                    .map(|n| provider_name(n))
                    .unwrap_or_else(|| provider_name(&base_url));
                Backend::OpenAi { name, base_url, model }
            }
        }
    }
}

impl LlmConfig {
    /// The model and its fallback, in the order they are tried.
    pub fn chain(&self) -> Vec<Backend> {
        std::iter::once(&self.primary).chain(&self.fallback).map(Endpoint::backend).collect()
    }
}

impl Backend {
    pub fn model(&self) -> &str {
        match self {
            Self::Gemini { model } | Self::OpenAi { model, .. } | Self::Ollama { model, .. } => model,
        }
    }

    /// The same provider with another model.
    pub fn with_model(&self, model: &str) -> Self {
        let mut other = self.clone();
        match &mut other {
            Self::Gemini { model: m } | Self::OpenAi { model: m, .. } | Self::Ollama { model: m, .. } => {
                *m = model.to_string();
            }
        }
        other
    }

    /// The Keychain account its API key is kept under; `None` for a model
    /// that runs on this machine and takes no key.
    pub fn key_name(&self) -> Option<&str> {
        match self {
            Self::Gemini { .. } => Some("gemini"),
            // Local by where it runs, whatever the config calls it.
            Self::OpenAi { name, base_url, .. } if !is_local(&provider_name(base_url)) => Some(name),
            Self::OpenAi { .. } | Self::Ollama { .. } => None,
        }
    }

    /// The provider as the window names it.
    pub fn provider_label(&self) -> String {
        match self {
            Self::Gemini { .. } => "Gemini".to_string(),
            Self::OpenAi { name, .. } => name.clone(),
            Self::Ollama { .. } => "Ollama".to_string(),
        }
    }
}

fn is_local(name: &str) -> bool {
    matches!(name, "localhost" | "127.0.0.1" | "0.0.0.0")
}

/// Asks each backend in turn and returns the first answer with the backend
/// that gave it. The last one gets `last_attempts` tries, since there is
/// nobody after it. `Err` is the last failure.
pub fn first_answer<'a, T>(
    chain: &'a [Backend],
    last_attempts: usize,
    mut ask: impl FnMut(&Backend) -> Result<T, String>,
) -> Result<(T, &'a Backend), String> {
    let mut last_error = String::from("no hay ningún modelo configurado");
    for (i, backend) in chain.iter().enumerate() {
        let attempts = if i + 1 == chain.len() { last_attempts.max(1) } else { 1 };
        for _ in 0..attempts {
            match ask(backend) {
                Ok(answer) => return Ok((answer, backend)),
                Err(e) => {
                    eprintln!("[stt-md] {} ({}) failed: {e}", backend.model(), backend.provider_label());
                    last_error = format!("{}: {e}", backend.model());
                }
            }
        }
    }
    Err(last_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Deserialize)]
    struct File {
        llm: Option<LlmConfig>,
    }

    fn parse(text: &str) -> Option<LlmConfig> {
        toml::from_str::<File>(text).unwrap().llm
    }

    fn openai(name: &str, base_url: &str, model: &str) -> Backend {
        Backend::OpenAi { name: name.into(), base_url: base_url.into(), model: model.into() }
    }

    #[test]
    fn the_llm_table_names_a_model_and_an_optional_fallback() {
        assert_eq!(parse(""), None);
        let llm = parse(
            r#"
[llm]
provider = "openai_compatible"
base_url = "https://openrouter.ai/api/v1/"
model = "proveedor/modelo-rapido"

[llm.fallback]
provider = "gemini"
model = "gemini-de-prueba"
"#,
        )
        .unwrap();
        assert_eq!(
            llm.chain(),
            vec![
                openai("openrouter.ai", "https://openrouter.ai/api/v1", "proveedor/modelo-rapido"),
                Backend::Gemini { model: "gemini-de-prueba".into() },
            ]
        );
        let alone = parse("[llm]\nprovider = \"gemini\"\nmodel = \"gemini-de-prueba\"\n").unwrap();
        assert_eq!(alone.chain().len(), 1);
        assert!(toml::from_str::<File>("[llm]\nprovider = \"otro\"\nmodel = \"x\"\n").is_err());
    }

    #[test]
    fn a_provider_is_named_after_its_host_unless_the_config_names_it() {
        assert_eq!(provider_name("https://openrouter.ai/api/v1"), "openrouter.ai");
        assert_eq!(provider_name("https://api.x.ai/v1"), "api.x.ai");
        assert_eq!(provider_name("http://localhost:11434/v1"), "localhost");
        assert_eq!(provider_name("API.Deepseek.com"), "api.deepseek.com");
        assert_eq!(provider_name(""), "openai-compatible");
        let named = Endpoint {
            provider: ProviderKind::OpenaiCompatible,
            base_url: Some("https://api.anthropic.com/v1/".into()),
            model: "modelo".into(),
            name: Some("Mi Clave; rm".into()),
        };
        // Whatever it is called, it is safe to hand to the Keychain tool.
        assert_eq!(named.backend(), openai("miclaverm", "https://api.anthropic.com/v1", "modelo"));
        let bare = Endpoint { provider: ProviderKind::OpenaiCompatible, base_url: None, model: " m ".into(), name: None };
        assert_eq!(bare.backend(), openai("api.openai.com", OPENAI_BASE_URL, "m"));
    }

    #[test]
    fn only_remote_providers_have_a_key() {
        assert_eq!(Backend::Gemini { model: "m".into() }.key_name(), Some("gemini"));
        assert_eq!(openai("openrouter.ai", "https://openrouter.ai/api/v1", "m").key_name(), Some("openrouter.ai"));
        assert_eq!(openai("localhost", "http://localhost:11434/v1", "m").key_name(), None);
        assert_eq!(openai("mi-ollama", "http://127.0.0.1:11434/v1", "m").key_name(), None);
        assert_eq!(Backend::Ollama { url: "http://localhost:11434".into(), model: "m".into() }.key_name(), None);
        let other = openai("api.x.ai", "https://api.x.ai/v1", "a").with_model("b");
        assert_eq!((other.model(), other.provider_label().as_str()), ("b", "api.x.ai"));
    }

    #[test]
    fn the_fallback_answers_when_the_first_model_fails() {
        let chain = [Backend::Gemini { model: "primero".into() }, openai("x", "http://x", "segundo")];
        let mut asked = Vec::new();
        let answer = first_answer(&chain, 2, |backend| {
            asked.push(backend.model().to_string());
            match backend.model() {
                "primero" => Err("sin cuota".to_string()),
                _ => Ok("hola"),
            }
        });
        assert_eq!(answer, Ok(("hola", &chain[1])));
        assert_eq!(asked, vec!["primero", "segundo"]);
    }

    #[test]
    fn the_first_model_that_answers_is_the_only_one_asked() {
        let chain = [Backend::Gemini { model: "primero".into() }, openai("x", "http://x", "segundo")];
        let mut calls = 0;
        let answer = first_answer(&chain, 2, |_| {
            calls += 1;
            Ok::<_, String>(7)
        });
        assert_eq!((answer.unwrap().1, calls), (&chain[0], 1));
    }

    #[test]
    fn when_every_model_fails_the_last_error_comes_back() {
        let chain = [Backend::Gemini { model: "primero".into() }, openai("x", "http://x", "segundo")];
        let mut asked = Vec::new();
        let answer: Result<((), _), _> = first_answer(&chain, 2, |backend| {
            asked.push(backend.model().to_string());
            Err(format!("falló {}", asked.len()))
        });
        // The last one is tried twice.
        assert_eq!(asked, vec!["primero", "segundo", "segundo"]);
        assert_eq!(answer, Err("segundo: falló 3".to_string()));
        let none: Result<((), _), _> = first_answer(&[], 2, |_| Ok(()));
        assert!(none.is_err());
    }
}
