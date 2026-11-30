//! The cleanup pass: the transcript through a language model.

use std::time::Duration;

use crate::config::Config;
use crate::llm::{self, provider};

/// A dictation as a model cleaned it.
pub struct Polished {
    pub text: String,
    pub model: String,
    /// The model reasoned before answering, which is why it took long.
    pub reasoned: bool,
    /// What it was told about thinking: "off", "minimal", "low"…
    pub thinking: &'static str,
}

/// The model's answer and the model that gave it, trying each configured
/// model in turn. `raw` is the dictation inside `prompt`: it sets how long
/// the answer may be. `Err` carries the last failure when none answered;
/// the caller pastes the raw transcript then.
pub fn polish(cfg: &Config, prompt: &str, raw: &str) -> Result<Polished, String> {
    polish_with(&cfg.dictation_chain(), cfg, prompt, raw)
}

/// [`polish`] with the models given, for trying one out from the window.
pub fn polish_with(chain: &[llm::Backend], cfg: &Config, prompt: &str, raw: &str) -> Result<Polished, String> {
    let timeout = Duration::from_secs(cfg.dictation.llm_timeout_secs.max(1));
    let cap = super::prompt::output_cap(raw);
    // One try each: someone is waiting with the cursor in a field.
    provider::first_answer(chain, 1, |backend| {
        llm::generate_quick(backend, prompt, cap, timeout).map_err(|e| format!("{e:#}"))
    })
    .map(|(answer, backend)| Polished {
        text: answer.text,
        model: backend.model().to_string(),
        reasoned: answer.reasoned,
        thinking: answer.thinking,
    })
}
