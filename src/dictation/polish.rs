//! The cleanup pass: the transcript through a language model.

use std::time::Duration;

use crate::config::Config;
use crate::llm::{self, provider};

/// The model's answer and the model that gave it, trying each configured
/// model in turn. `Err` carries the last failure when none answered; the
/// caller pastes the raw transcript then.
pub fn polish(cfg: &Config, prompt: &str) -> Result<(String, String), String> {
    let timeout = Duration::from_secs(cfg.dictation.llm_timeout_secs.max(1));
    let chain = cfg.dictation_chain();
    // One try each: someone is waiting with the cursor in a field.
    provider::first_answer(&chain, 1, |backend| {
        let text = llm::generate(backend, prompt, false, timeout).map_err(|e| format!("{e:#}"))?;
        if text.trim().is_empty() { Err("devolvió un texto vacío".to_string()) } else { Ok(text) }
    })
    .map(|(text, backend)| (text, backend.model().to_string()))
}
