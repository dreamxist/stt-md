//! The cleanup pass: the transcript through a language model.

use std::time::Duration;

use crate::config::Config;
use crate::llm::{gemini, ollama};

/// The model's answer and the model that gave it, trying each configured
/// model in turn. `Err` carries the last failure when none answered; the
/// caller pastes the raw transcript then.
pub fn polish(cfg: &Config, prompt: &str) -> Result<(String, String), String> {
    let timeout = Duration::from_secs(cfg.dictation.llm_timeout_secs.max(1));
    let mut last_error = String::from("no hay modelo configurado para pulir");
    for model in cfg.dictation_models() {
        let reply = if model.starts_with("gemini-") {
            gemini::generate_text(prompt, &model, timeout)
        } else {
            ollama::generate_text(prompt, &model, &cfg.ollama_url, timeout)
        };
        match reply {
            Ok(text) if !text.trim().is_empty() => return Ok((text, model)),
            Ok(_) => last_error = format!("{model} devolvió un texto vacío"),
            Err(e) => {
                eprintln!("[stt-md] dictation cleanup with {model} failed: {e:#}");
                last_error = format!("{model}: {e}");
            }
        }
    }
    Err(last_error)
}
