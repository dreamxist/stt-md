//! LLM API keys, one per provider: asked for in a native dialog, kept in
//! the login Keychain, read by the summarizer and the dictation cleanup.
//!
//! Not in the config file, which sits next to the recordings and is easy to
//! share by accident, and not baked in at build time: the repo is public and
//! the binary would carry it. An app opened from Finder doesn't inherit shell
//! variables, so the Keychain is what it actually reads. Every access goes
//! through `/usr/bin/security`, which owns the item it creates, so a rebuilt
//! (re-signed) app never triggers a Keychain permission prompt.

use anyhow::{Context, Result};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::llm::Provider;

const SERVICE: &str = "stt-md";
const ACCOUNT: &str = crate::llm::provider::GEMINI_ACCOUNT;

/// `GEMINI_API_KEY` if set, else the Keychain item.
pub fn gemini_key() -> Option<String> {
    if let Ok(key) = std::env::var("GEMINI_API_KEY")
        && !key.trim().is_empty()
    {
        return Some(key.trim().to_string());
    }
    read_key(ACCOUNT)
}

/// The key a provider is called with; `None` for local models.
pub fn key_for(provider: &Provider) -> Option<String> {
    match provider {
        Provider::Gemini { .. } => gemini_key(),
        _ => read_key(&provider.key_account()?),
    }
}

fn read_key(account: &str) -> Option<String> {
    let out = Command::new("/usr/bin/security")
        .args(["find-generic-password", "-s", SERVICE, "-a", account, "-w"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let key = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !key.is_empty()).then_some(key)
}

/// Stores the key, replacing any previous one. The key goes through stdin of
/// `security -i`, not its arguments, so it never shows up in `ps`.
pub fn save_gemini_key(key: &str) -> Result<()> {
    save_key(ACCOUNT, "stt-md Gemini API key", key)
}

pub fn save_key_for(provider: &Provider, key: &str) -> Result<()> {
    let account = provider.key_account().context("este proveedor no usa key")?;
    let label = format!("stt-md {} API key", provider.key_name());
    save_key(&account, &label, key)
}

fn save_key(account: &str, label: &str, key: &str) -> Result<()> {
    anyhow::ensure!(
        is_plausible_key(key),
        "la key tiene caracteres que no corresponden a una API key"
    );
    anyhow::ensure!(
        account.chars().all(|c| c.is_ascii_alphanumeric() || ".:-_[]".contains(c))
            && label.chars().all(|c| c.is_ascii_alphanumeric() || " .:-_[]".contains(c)),
        "nombre de proveedor inválido"
    );
    let mut child = Command::new("/usr/bin/security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to run security")?;
    writeln!(
        child.stdin.take().context("no stdin for security")?,
        "add-generic-password -U -s {SERVICE} -a {account} -l \"{label}\" -w {key}"
    )?;
    let out = child.wait_with_output()?;
    let err = String::from_utf8_lossy(&out.stderr);
    anyhow::ensure!(out.status.success() && err.trim().is_empty(), "security: {}", err.trim());
    Ok(())
}

pub fn delete_key_for(provider: &Provider) -> Result<()> {
    let account = provider.key_account().context("este proveedor no usa key")?;
    let out = Command::new("/usr/bin/security")
        .args(["delete-generic-password", "-s", SERVICE, "-a", &account])
        .output()?;
    anyhow::ensure!(out.status.success(), "no había una key guardada");
    Ok(())
}

/// Keys are URL-safe tokens (`AIza…`, `sk-…`, `xai-…`); anything else (a
/// pasted sentence, a quote) would also break the `security -i` command line.
fn is_plausible_key(key: &str) -> bool {
    (20..=200).contains(&key.len())
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Asks Gemini to list its models with this key: proves it works before it is
/// trusted with a meeting.
pub fn validate_gemini_key(key: &str) -> Result<()> {
    let resp = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?
        .get("https://generativelanguage.googleapis.com/v1beta/models?pageSize=1")
        .header("x-goog-api-key", key)
        .send()
        .context("no se pudo conectar con Gemini")?;
    let status = resp.status();
    anyhow::ensure!(status.is_success(), "Gemini rechazó la key ({status})");
    Ok(())
}

/// Lists the models with this key: proves it works before it is trusted
/// with a meeting. Only a refused key fails; an endpoint without `/models`
/// is given the benefit of the doubt.
pub fn validate_key_for(provider: &Provider, key: &str) -> Result<()> {
    let Provider::OpenAiCompatible { base_url, .. } = provider else {
        return validate_gemini_key(key);
    };
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let resp = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()?
        .get(&url)
        .bearer_auth(key)
        .send()
        .with_context(|| format!("no se pudo conectar con {}", provider.key_name()))?;
    let status = resp.status();
    anyhow::ensure!(
        !matches!(status.as_u16(), 401 | 403),
        "{} rechazó la key ({status})",
        provider.key_name()
    );
    Ok(())
}

/// Native dialog with a hidden text field. `None` when cancelled.
pub fn ask_for_key(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || ".:-_".contains(*c)).collect();
    let script = format!(
        r#"display dialog "Pega tu API key de {name}. Se guarda en el Llavero de macOS y se usa para resumir las reuniones y pulir los dictados; si falla, stt-md usa el respaldo." with title "stt-md" default answer "" with hidden answer buttons {{"Cancelar", "Guardar"}} default button "Guardar" cancel button "Cancelar"
text returned of result"#
    );
    let out = Command::new("osascript").args(["-e", &script]).output().ok()?;
    let key = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !key.is_empty()).then_some(key)
}

pub fn show_message(title: &str, message: &str) {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display dialog \"{}\" with title \"{}\" buttons {{\"OK\"}} default button \"OK\"",
        esc(message),
        esc(title)
    );
    let _ = Command::new("osascript").args(["-e", &script]).output();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plausible_keys_are_url_safe_tokens() {
        assert!(is_plausible_key("AIzaSyA-fake_key_0123456789abcdefghij"));
        assert!(!is_plausible_key("AIza fake key with spaces 0123456789"));
        assert!(!is_plausible_key("AIza\"; delete-keychain x"));
        assert!(!is_plausible_key("short"));
        assert!(is_plausible_key("sk-or-v1-0123456789abcdef0123456789abcdef"));
    }
}
