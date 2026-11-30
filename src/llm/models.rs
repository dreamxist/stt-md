//! The models OpenRouter offers, read from its public list at runtime, and
//! the presets the «Dictado» section offers for the cleanup.
//!
//! No model of OpenRouter's is named in this file: they change every few
//! weeks, and a name that is gone is worse than a field to type one in.

use serde::{Deserialize, Serialize};

use super::provider::{Endpoint, ProviderKind};

pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const OPENROUTER_MODELS_URL: &str = "https://openrouter.ai/api/v1/models";

/// The makers whose models the list offers: the ones the cleanup was asked
/// to be tried with. Any other model can still be typed in.
pub const OFFERED_MAKERS: [&str; 4] = ["deepseek", "qwen", "moonshotai", "z-ai"];
/// How many models of each maker are offered, newest first.
const PER_MAKER: usize = 4;

/// What a model does before it answers.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Reasons {
    /// It does not reason.
    Never,
    /// It can, and a dictation asks it not to.
    Optional,
    /// It always does: slow for a dictation.
    Always,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub reasons: Reasons,
    #[serde(skip)]
    created: i64,
}

#[derive(Deserialize)]
struct List {
    #[serde(default)]
    data: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct Listed {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    created: i64,
    #[serde(default)]
    architecture: Architecture,
    reasoning: Option<ListedReasoning>,
}

#[derive(Deserialize, Default)]
struct Architecture {
    #[serde(default)]
    output_modalities: Vec<String>,
}

#[derive(Deserialize)]
struct ListedReasoning {
    #[serde(default)]
    mandatory: bool,
}

/// Every model of the list that writes text, newest first. An entry that
/// does not look like a model is skipped, not an error: the list is theirs
/// to change. Variants (`:batch`, `:free`) and moving aliases (`~maker/…`)
/// are left out, since they are the same models under another deal.
pub fn parse_models(body: &str) -> anyhow::Result<Vec<Model>> {
    let list: List = serde_json::from_str(body).map_err(|e| anyhow::anyhow!("not a model list: {e}"))?;
    let mut models: Vec<Model> = list
        .data
        .into_iter()
        .filter_map(|entry| serde_json::from_value::<Listed>(entry).ok())
        .filter(|m| !m.id.contains(':') && !m.id.starts_with('~') && m.id.contains('/'))
        .filter(|m| m.architecture.output_modalities.iter().any(|o| o == "text"))
        .map(|m| Model {
            reasons: match &m.reasoning {
                None => Reasons::Never,
                Some(r) if r.mandatory => Reasons::Always,
                Some(_) => Reasons::Optional,
            },
            name: if m.name.trim().is_empty() { m.id.clone() } else { m.name },
            id: m.id,
            created: m.created,
        })
        .collect();
    models.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| a.id.cmp(&b.id)));
    Ok(models)
}

/// The short list the window shows: the newest models of each offered
/// maker that do not have to reason, maker by maker.
pub fn offered(models: &[Model]) -> Vec<Model> {
    OFFERED_MAKERS
        .iter()
        .flat_map(|maker| {
            models
                .iter()
                .filter(move |m| m.id.split('/').next() == Some(maker) && m.reasons != Reasons::Always)
                .take(PER_MAKER)
        })
        .cloned()
        .collect()
}

/// What the list says about a model, if it is there.
pub fn reasons(models: &[Model], id: &str) -> Option<Reasons> {
    models.iter().find(|m| m.id == id).map(|m| m.reasons)
}

/// A provider the window can switch dictation to with one click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Gemini,
    OpenRouter,
}

impl Preset {
    pub const ALL: [Self; 2] = [Self::Gemini, Self::OpenRouter];

    /// The word the page sends.
    pub fn word(self) -> &'static str {
        match self {
            Self::Gemini => "gemini",
            Self::OpenRouter => "openrouter",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Gemini => "Gemini Flash",
            Self::OpenRouter => "OpenRouter",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.word() == word)
    }

    /// The preset an endpoint belongs to, to mark it in the window.
    pub fn of(endpoint: &Endpoint) -> Option<Self> {
        match endpoint.provider {
            ProviderKind::Gemini => Some(Self::Gemini),
            ProviderKind::OpenaiCompatible => endpoint
                .base_url
                .as_deref()
                .is_some_and(super::openai::takes_reasoning)
                .then_some(Self::OpenRouter),
        }
    }

    /// The `[dictation.llm]` this preset writes, with the model given.
    pub fn endpoint(self, model: &str) -> Endpoint {
        Endpoint {
            provider: match self {
                Self::Gemini => ProviderKind::Gemini,
                Self::OpenRouter => ProviderKind::OpenaiCompatible,
            },
            base_url: (self == Self::OpenRouter).then(|| OPENROUTER_BASE_URL.to_string()),
            model: model.trim().to_string(),
            name: None,
        }
    }
}

/// Whether a model name typed in the window can go into `config.toml` and
/// a request: the characters model ids are made of, nothing else.
pub fn is_model_id(model: &str) -> bool {
    (1..=120).contains(&model.len())
        && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/' | ':' | '~'))
}

/// "openrouter|maker/model" as the page sends a choice.
pub fn parse_choice(arg: &str) -> Option<(Preset, String)> {
    let (preset, model) = arg.split_once('|')?;
    let model = model.trim();
    Some((Preset::parse(preset)?, model.to_string())).filter(|_| is_model_id(model))
}

/// Reads OpenRouter's list. No key: the endpoint is public.
pub fn fetch_openrouter(timeout: std::time::Duration) -> anyhow::Result<Vec<Model>> {
    let client = reqwest::blocking::Client::builder().timeout(timeout).build()?;
    let resp = client.get(OPENROUTER_MODELS_URL).send()?;
    anyhow::ensure!(resp.status().is_success(), "{} answered {}", OPENROUTER_MODELS_URL, resp.status());
    parse_models(&resp.text()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("fixtures/openrouter-models.json");

    fn ids(models: &[Model]) -> Vec<&str> {
        models.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn the_list_keeps_the_text_models_newest_first() {
        let models = parse_models(FIXTURE).unwrap();
        // Out: the batch variant, the alias, the image model, the entry with no id.
        assert_eq!(
            ids(&models),
            vec![
                "otrolab/prueba-mini",
                "z-ai/prueba-prime",
                "deepseek/prueba-flash",
                "moonshotai/prueba-k",
                "qwen/prueba-instruct"
            ]
        );
        assert_eq!(models[2].name, "DeepSeek: Prueba Flash");
    }

    #[test]
    fn the_list_says_which_models_reason() {
        let models = parse_models(FIXTURE).unwrap();
        assert_eq!(reasons(&models, "deepseek/prueba-flash"), Some(Reasons::Optional));
        assert_eq!(reasons(&models, "qwen/prueba-instruct"), Some(Reasons::Never));
        // No `reasoning` key at all is the same as null.
        assert_eq!(reasons(&models, "moonshotai/prueba-k"), Some(Reasons::Never));
        assert_eq!(reasons(&models, "z-ai/prueba-prime"), Some(Reasons::Always));
        assert_eq!(reasons(&models, "no/existe"), None);
    }

    #[test]
    fn only_the_offered_makers_models_that_can_skip_reasoning_are_offered() {
        let models = parse_models(FIXTURE).unwrap();
        assert_eq!(
            ids(&offered(&models)),
            vec!["deepseek/prueba-flash", "qwen/prueba-instruct", "moonshotai/prueba-k"]
        );
        // Never more than a few per maker, and the newest ones.
        let many: Vec<Model> = (0..10)
            .map(|i| Model { id: format!("qwen/m{i}"), name: String::new(), reasons: Reasons::Never, created: i })
            .rev()
            .collect();
        assert_eq!(ids(&offered(&many)), vec!["qwen/m9", "qwen/m8", "qwen/m7", "qwen/m6"]);
    }

    #[test]
    fn a_list_that_is_not_one_is_an_error_and_an_empty_one_is_empty() {
        assert!(parse_models("<html>502</html>").is_err());
        assert!(parse_models("{}").unwrap().is_empty());
        assert!(parse_models(r#"{"data":[{"id":7},"x",null]}"#).unwrap().is_empty());
    }

    #[test]
    fn presets_write_the_endpoint_they_stand_for() {
        let gemini = Preset::Gemini.endpoint(" gemini-de-prueba ");
        assert_eq!((gemini.provider, gemini.base_url.as_deref(), gemini.model.as_str()), (ProviderKind::Gemini, None, "gemini-de-prueba"));
        let router = Preset::OpenRouter.endpoint("maker/modelo");
        assert_eq!(router.provider, ProviderKind::OpenaiCompatible);
        assert_eq!(router.base_url.as_deref(), Some(OPENROUTER_BASE_URL));
        for preset in Preset::ALL {
            assert_eq!(Preset::parse(preset.word()), Some(preset));
            assert_eq!(Preset::of(&preset.endpoint("m")), Some(preset));
        }
        let other = Endpoint {
            provider: ProviderKind::OpenaiCompatible,
            base_url: Some("https://api.example.com/v1".into()),
            model: "m".into(),
            name: None,
        };
        assert_eq!(Preset::of(&other), None);
    }

    #[test]
    fn a_choice_from_the_page_is_a_preset_and_a_plain_model_id() {
        assert_eq!(parse_choice("openrouter|maker/modelo-1.5:free"), Some((Preset::OpenRouter, "maker/modelo-1.5:free".into())));
        assert_eq!(parse_choice("gemini| gemini-de-prueba "), Some((Preset::Gemini, "gemini-de-prueba".into())));
        for bad in ["openrouter|", "otro|m", "openrouter", "openrouter|a b", "openrouter|m\"\nx = 1", "gemini|ñ"] {
            assert_eq!(parse_choice(bad), None, "{bad}");
        }
    }
}
