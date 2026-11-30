//! Which LLM answers, in what order. Two kinds of endpoint cover every
//! provider: Gemini's own API (kept for its spend tracking) and the
//! OpenAI-compatible chat completions that OpenRouter, OpenAI, xAI, DeepSeek,
//! Anthropic and Ollama's `/v1` all speak. Ollama's native API stays as the
//! local last resort it already was.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provider {
    Gemini { model: String },
    OpenAiCompatible { base_url: String, model: String },
    Ollama { url: String, model: String },
}

impl Provider {
    /// The model as it shows in notes, the log and the window.
    pub fn label(&self) -> String {
        match self {
            Self::Gemini { model } | Self::Ollama { model, .. } => model.clone(),
            Self::OpenAiCompatible { base_url, model } => format!("{model} ({})", host(base_url)),
        }
    }

    /// The Keychain account its key lives under; `None` for local Ollama.
    pub fn key_account(&self) -> Option<String> {
        match self {
            Self::Gemini { .. } => Some(GEMINI_ACCOUNT.to_string()),
            Self::OpenAiCompatible { base_url, .. } => Some(account_for(base_url)),
            Self::Ollama { .. } => None,
        }
    }

    /// How the window names whose key it asks for.
    pub fn key_name(&self) -> String {
        match self {
            Self::Gemini { .. } => "Gemini".to_string(),
            Self::OpenAiCompatible { base_url, .. } => host(base_url),
            Self::Ollama { .. } => "Ollama".to_string(),
        }
    }

    /// Runs on this machine: no key, and slower to answer the first time.
    pub fn is_local(&self) -> bool {
        match self {
            Self::Ollama { .. } => true,
            Self::OpenAiCompatible { base_url, .. } => {
                is_loopback(&host(base_url))
            }
            Self::Gemini { .. } => false,
        }
    }

    /// A bare model name, as the `resummarize` helper and old configs give it.
    pub fn from_model_name(model: &str, ollama_url: &str) -> Self {
        if model.starts_with("gemini-") {
            Self::Gemini { model: model.to_string() }
        } else {
            Self::Ollama { url: ollama_url.to_string(), model: model.to_string() }
        }
    }
}

pub const GEMINI_ACCOUNT: &str = "gemini";
pub const PROVIDER_GEMINI: &str = "gemini";
pub const PROVIDER_OPENAI_COMPATIBLE: &str = "openai_compatible";

/// One endpoint as written in `config.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The `[llm]` block. Empty means the settings from before it existed:
/// `summary_model` or a saved Gemini key, then `ollama_model`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LlmConfig {
    #[serde(flatten)]
    pub primary: LlmTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<LlmTarget>,
}

impl LlmTarget {
    fn resolve(&self) -> Result<Provider, String> {
        let model = self.model.as_deref().map(str::trim).filter(|m| !m.is_empty());
        match self.provider.as_deref().map(str::trim) {
            Some(PROVIDER_GEMINI) => Ok(Provider::Gemini {
                model: model.unwrap_or(super::gemini::DEFAULT_MODEL).to_string(),
            }),
            Some(PROVIDER_OPENAI_COMPATIBLE) => {
                let base_url = self
                    .base_url
                    .as_deref()
                    .map(|u| u.trim().trim_end_matches('/'))
                    // Plain http would send the key and the transcript in the
                    // clear; only a model on this Mac may skip TLS.
                    .filter(|u| u.starts_with("https://") || (u.starts_with("http://") && is_loopback(&host(u))))
                    .ok_or("[llm] openai_compatible necesita base_url https:// (http:// solo para localhost)")?;
                let model = model.ok_or("[llm] openai_compatible necesita model")?;
                Ok(Provider::OpenAiCompatible { base_url: base_url.to_string(), model: model.to_string() })
            }
            Some(other) => Err(format!("[llm] provider desconocido: «{other}» (gemini u openai_compatible)")),
            None => Err("[llm] falta provider".to_string()),
        }
    }
}

impl LlmConfig {
    pub fn is_set(&self) -> bool {
        self.primary != LlmTarget::default() || self.fallback.is_some()
    }

    /// Errors for `Config::validate`, so a typo shows up when the config is
    /// loaded and not as a meeting without a summary.
    pub fn check(&self) -> Result<(), String> {
        if !self.is_set() {
            return Ok(());
        }
        self.primary.resolve()?;
        if let Some(f) = &self.fallback {
            f.resolve().map_err(|e| e.replace("[llm]", "[llm.fallback]"))?;
        }
        Ok(())
    }
}

/// Preferred first. Whatever is configured, local Ollama stays the last
/// resort when no fallback is named, as it always was: a note or a dictation
/// should still get something with no network.
pub fn chain(
    llm: &LlmConfig,
    summary_model: Option<&str>,
    ollama_model: &str,
    ollama_url: &str,
    has_gemini_key: bool,
) -> Vec<Provider> {
    let local = Provider::Ollama { url: ollama_url.to_string(), model: ollama_model.to_string() };
    if !llm.is_set() {
        let cloud = summary_model
            .map(str::to_string)
            .or_else(|| has_gemini_key.then(|| super::gemini::DEFAULT_MODEL.to_string()));
        let mut out: Vec<Provider> = cloud.iter().map(|m| Provider::from_model_name(m, ollama_url)).collect();
        if !out.contains(&local) {
            out.push(local);
        }
        return out;
    }
    let mut out = Vec::new();
    if let Ok(p) = llm.primary.resolve() {
        out.push(p);
    }
    match llm.fallback.as_ref().map(LlmTarget::resolve) {
        Some(Ok(p)) => out.push(p),
        Some(Err(_)) => {}
        None => out.push(local),
    }
    out.dedup();
    if out.is_empty() {
        out.push(Provider::Ollama { url: ollama_url.to_string(), model: ollama_model.to_string() });
    }
    out
}

/// One Keychain entry per provider: the host of its base URL, so OpenRouter
/// and OpenAI keys never overwrite each other.
pub fn account_for(base_url: &str) -> String {
    format!("llm:{}", host(base_url))
}

fn is_loopback(host: &str) -> bool {
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    name == "localhost" || name.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn host(base_url: &str) -> String {
    let rest = base_url.split_once("://").map_or(base_url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    host.to_ascii_lowercase()
}

/// Try each provider in turn and keep the first answer `f` accepts. Errors
/// are logged and the next one is tried.
pub fn first_ok<'a, T>(
    providers: &'a [Provider],
    mut f: impl FnMut(&'a Provider) -> anyhow::Result<T>,
) -> Result<(T, &'a Provider), String> {
    let mut last = String::from("ningún modelo configurado");
    for p in providers {
        match f(p) {
            Ok(v) => return Ok((v, p)),
            Err(e) => {
                eprintln!("[stt-md] {} failed: {e:#}", p.label());
                last = format!("{e:#}");
            }
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLLAMA: &str = "http://localhost:11434";

    #[test]
    fn plain_http_is_only_accepted_for_this_machine() {
        let target = |url: &str| LlmTarget {
            provider: Some(PROVIDER_OPENAI_COMPATIBLE.into()),
            base_url: Some(url.into()),
            model: Some("m".into()),
        };
        assert!(target("http://localhost:11434/v1").resolve().is_ok());
        assert!(target("http://[::1]:11434/v1").resolve().is_ok());
        assert!(target("http://[0:0:0:0:0:0:0:1]:11434/v1").resolve().is_ok());
        assert!(target("http://127.0.0.2:11434/v1").resolve().is_ok());
        assert!(target("https://api.example.test/v1").resolve().is_ok());
        assert!(target("http://api.example.test/v1").resolve().is_err());
        assert!(target("http://localhost.example.test/v1").resolve().is_err());
    }

    fn local() -> Provider {
        Provider::Ollama { url: OLLAMA.into(), model: "qwen2.5:7b".into() }
    }

    fn parse(text: &str) -> LlmConfig {
        #[derive(Deserialize)]
        struct Wrap {
            #[serde(default)]
            llm: LlmConfig,
        }
        toml::from_str::<Wrap>(text).unwrap().llm
    }

    #[test]
    fn without_an_llm_block_the_old_settings_decide() {
        let none = LlmConfig::default();
        assert_eq!(chain(&none, None, "qwen2.5:7b", OLLAMA, false), vec![local()]);
        assert_eq!(
            chain(&none, None, "qwen2.5:7b", OLLAMA, true),
            vec![Provider::Gemini { model: crate::llm::gemini::DEFAULT_MODEL.into() }, local()]
        );
        assert_eq!(
            chain(&none, Some("gemini-x-pro"), "qwen2.5:7b", OLLAMA, false),
            vec![Provider::Gemini { model: "gemini-x-pro".into() }, local()]
        );
        assert_eq!(chain(&parse(""), None, "qwen2.5:7b", OLLAMA, false), vec![local()]);
    }

    #[test]
    fn an_openai_compatible_provider_comes_first_and_ollama_stays_last() {
        let llm = parse(
            "[llm]\nprovider = \"openai_compatible\"\nbase_url = \"https://openrouter.ai/api/v1/\"\nmodel = \"vendor/model-x\"\n",
        );
        assert_eq!(llm.check(), Ok(()));
        let c = chain(&llm, Some("gemini-ignored"), "qwen2.5:7b", OLLAMA, true);
        assert_eq!(
            c,
            vec![
                Provider::OpenAiCompatible { base_url: "https://openrouter.ai/api/v1".into(), model: "vendor/model-x".into() },
                local()
            ]
        );
        assert_eq!(c[0].key_account().as_deref(), Some("llm:openrouter.ai"));
        assert_eq!(c[0].key_name(), "openrouter.ai");
        assert_eq!(c[0].label(), "vendor/model-x (openrouter.ai)");
    }

    #[test]
    fn a_named_fallback_replaces_the_local_one() {
        let llm = parse(
            "[llm]\nprovider = \"gemini\"\n\n[llm.fallback]\nprovider = \"openai_compatible\"\nbase_url = \"http://localhost:11434/v1\"\nmodel = \"qwen2.5:7b\"\n",
        );
        let c = chain(&llm, None, "qwen2.5:7b", OLLAMA, false);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], Provider::Gemini { model: crate::llm::gemini::DEFAULT_MODEL.into() });
        assert!(c[1].is_local());
        assert_eq!(c[1].key_account().as_deref(), Some("llm:localhost:11434"));
    }

    #[test]
    fn mistakes_in_the_block_are_reported() {
        let missing = parse("[llm]\nprovider = \"openai_compatible\"\nmodel = \"m\"\n");
        assert!(missing.check().unwrap_err().contains("base_url"));
        let unknown = parse("[llm]\nprovider = \"anthropic\"\n");
        assert!(unknown.check().unwrap_err().contains("anthropic"));
        let bad_fallback = parse("[llm]\nprovider = \"gemini\"\n[llm.fallback]\nprovider = \"openai_compatible\"\n");
        assert!(bad_fallback.check().unwrap_err().starts_with("[llm.fallback]"));
        // A broken block still leaves something to answer.
        assert_eq!(chain(&unknown, None, "qwen2.5:7b", OLLAMA, false), vec![local()]);
    }

    #[test]
    fn keys_are_kept_per_host() {
        assert_eq!(account_for("https://api.openai.com/v1"), "llm:api.openai.com");
        assert_eq!(account_for("https://API.x.ai/v1/"), "llm:api.x.ai");
        assert_eq!(account_for("https://user@api.deepseek.com"), "llm:api.deepseek.com");
        assert_ne!(account_for("https://api.anthropic.com/v1/"), account_for("https://openrouter.ai/api/v1"));
    }

    #[test]
    fn the_first_provider_that_answers_wins() {
        let providers = vec![
            Provider::Gemini { model: "gemini-a".into() },
            Provider::OpenAiCompatible { base_url: "https://example.test/v1".into(), model: "b".into() },
            local(),
        ];
        let mut tried = Vec::new();
        let (answer, by) = first_ok(&providers, |p| {
            tried.push(p.label());
            match p {
                Provider::Gemini { .. } => anyhow::bail!("quota"),
                _ => Ok("ok"),
            }
        })
        .unwrap();
        assert_eq!(answer, "ok");
        assert_eq!(by.label(), "b (example.test)");
        assert_eq!(tried, vec!["gemini-a", "b (example.test)"]);

        let none = first_ok(&providers, |_| -> anyhow::Result<()> { anyhow::bail!("down") });
        assert_eq!(none.unwrap_err(), "down");
    }
}
