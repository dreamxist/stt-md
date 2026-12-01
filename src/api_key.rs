//! The Gemini API key: asked for in a native dialog, kept in the login
//! Keychain (the Credential Manager on Windows), read by the summarizer.
//!
//! Not in the config file, which sits next to the recordings and is easy to
//! share by accident, and not baked in at build time: the repo is public and
//! the binary would carry it. An app opened from Finder doesn't inherit shell
//! variables, so the Keychain is what it actually reads. Every access goes
//! through `/usr/bin/security`, which owns the item it creates, so a rebuilt
//! (re-signed) app never triggers a Keychain permission prompt.

use anyhow::{Context, Result};
#[cfg(target_os = "macos")]
use std::io::Write;
#[cfg(target_os = "macos")]
use std::process::{Command, Stdio};
use std::time::Duration;

/// Where the keys are kept, as the messages name it.
#[cfg(target_os = "macos")]
pub const STORE: &str = "el Llavero";
#[cfg(not(target_os = "macos"))]
pub const STORE: &str = "el Administrador de credenciales de Windows";

const SERVICE: &str = "stt-md";
const ACCOUNT: &str = "gemini";

/// `GEMINI_API_KEY` if set, else the Keychain item.
pub fn gemini_key() -> Option<String> {
    if let Ok(key) = std::env::var("GEMINI_API_KEY")
        && !key.trim().is_empty()
    {
        return Some(key.trim().to_string());
    }
    keychain_key(ACCOUNT)
}

/// The API key of a provider, by the name it is kept under: "gemini", or
/// the name of an OpenAI-compatible provider ("openrouter.ai").
pub fn key_for(provider: &str) -> Option<String> {
    if provider == ACCOUNT { gemini_key() } else { keychain_key(provider) }
}

/// A provider name is the Keychain account, and ends up on a `security`
/// command line: hosts and simple words only.
fn is_account(provider: &str) -> bool {
    (1..=80).contains(&provider.len())
        && provider.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn keychain_key(account: &str) -> Option<String> {
    if !is_account(account) {
        return None;
    }
    platform::read(account)
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    pub fn read(account: &str) -> Option<String> {
        let out = Command::new("/usr/bin/security")
            .args(["find-generic-password", "-s", SERVICE, "-a", account, "-w"])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let key = String::from_utf8(out.stdout).ok()?.trim().to_string();
        (out.status.success() && !key.is_empty()).then_some(key)
    }

    /// The key goes through stdin of `security -i`, not its arguments, so
    /// it never shows up in `ps`.
    pub fn write(provider: &str, key: &str) -> Result<()> {
        let mut child = Command::new("/usr/bin/security")
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("failed to run security")?;
        writeln!(
            child.stdin.take().context("no stdin for security")?,
            "add-generic-password -U -s {SERVICE} -a {provider} -l \"stt-md API key ({provider})\" -w {key}"
        )?;
        let out = child.wait_with_output()?;
        let err = String::from_utf8_lossy(&out.stderr);
        anyhow::ensure!(out.status.success() && err.trim().is_empty(), "security: {}", err.trim());
        Ok(())
    }

    pub fn delete(provider: &str) -> Result<()> {
        let out = Command::new("/usr/bin/security")
            .args(["delete-generic-password", "-s", SERVICE, "-a", provider])
            .output()?;
        anyhow::ensure!(out.status.success(), "no había una key guardada");
        Ok(())
    }
}

#[cfg(windows)]
mod platform {
    use super::*;

    fn entry(account: &str) -> Result<keyring::Entry> {
        keyring::Entry::new(SERVICE, account).context("no se pudo abrir el Administrador de credenciales")
    }

    pub fn read(account: &str) -> Option<String> {
        let key = entry(account).ok()?.get_password().ok()?;
        let key = key.trim().to_string();
        (!key.is_empty()).then_some(key)
    }

    pub fn write(provider: &str, key: &str) -> Result<()> {
        entry(provider)?.set_password(key).context("no se pudo guardar la key")
    }

    pub fn delete(provider: &str) -> Result<()> {
        match entry(provider)?.delete_credential() {
            Ok(()) => Ok(()),
            Err(keyring::Error::NoEntry) => anyhow::bail!("no había una key guardada"),
            Err(e) => Err(e).context("no se pudo borrar la key"),
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use super::*;

    pub fn read(_account: &str) -> Option<String> {
        None
    }

    pub fn write(_provider: &str, _key: &str) -> Result<()> {
        anyhow::bail!("este sistema no tiene dónde guardar la key; usa GEMINI_API_KEY")
    }

    pub fn delete(_provider: &str) -> Result<()> {
        anyhow::bail!("no había una key guardada")
    }
}

/// Stores the key, replacing any previous one.
pub fn save_gemini_key(key: &str) -> Result<()> {
    save_key(ACCOUNT, key)
}

/// Stores the key of any provider, one Keychain item per provider name.
pub fn save_key(provider: &str, key: &str) -> Result<()> {
    anyhow::ensure!(is_account(provider), "el nombre del proveedor no sirve para el Llavero: {provider}");
    anyhow::ensure!(is_plausible_key(key), "la key tiene caracteres que no corresponden a una API key");
    platform::write(provider, key)
}

pub fn delete_gemini_key() -> Result<()> {
    delete_key(ACCOUNT)
}

pub fn delete_key(provider: &str) -> Result<()> {
    anyhow::ensure!(is_account(provider), "el nombre del proveedor no sirve para el Llavero: {provider}");
    platform::delete(provider)
}

/// API keys are URL-safe tokens (`AIza…`, `sk-…`, `xai-…`); anything else (a
/// pasted sentence, a quote) would also break the `security -i` command line.
fn is_plausible_key(key: &str) -> bool {
    (20..=300).contains(&key.len())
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

/// Native dialog with a hidden text field. `None` when cancelled.
/// `provider` is shown as given: "Gemini", "openrouter.ai".
#[cfg(target_os = "macos")]
pub fn ask_for_key(provider: &str) -> Option<String> {
    let provider: String = provider.chars().filter(|c| *c != '"' && *c != '\\').collect();
    let script = format!(
        r#"display dialog "Pega tu API key de {provider}. Se guarda en el Llavero de macOS y se usa para resumir las reuniones y pulir los dictados; nunca se escribe en config.toml." with title "stt-md" default answer "" with hidden answer buttons {{"Cancelar", "Guardar"}} default button "Guardar" cancel button "Cancelar"
text returned of result"#
    );
    let out = Command::new("osascript").args(["-e", &script]).output().ok()?;
    let key = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !key.is_empty()).then_some(key)
}

#[cfg(target_os = "macos")]
pub fn show_message(title: &str, message: &str) {
    let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display dialog \"{}\" with title \"{}\" buttons {{\"OK\"}} default button \"OK\"",
        esc(message),
        esc(title)
    );
    let _ = Command::new("osascript").args(["-e", &script]).output();
}

/// A small Windows Forms dialog with a masked field, through PowerShell,
/// which every Windows 10 and 11 has. The text travels in an environment
/// variable, never inside the script, and the key comes back on stdout.
#[cfg(windows)]
pub fn ask_for_key(provider: &str) -> Option<String> {
    const SCRIPT: &str = r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
[System.Windows.Forms.Application]::EnableVisualStyles()
$f = New-Object System.Windows.Forms.Form
$f.Text = 'stt-md'
$f.FormBorderStyle = 'FixedDialog'; $f.MaximizeBox = $false; $f.MinimizeBox = $false
$f.StartPosition = 'CenterScreen'; $f.TopMost = $true; $f.ShowInTaskbar = $true
$f.AutoScaleMode = 'Font'
$f.Font = New-Object System.Drawing.Font('Segoe UI', 9)
$f.ClientSize = New-Object System.Drawing.Size(440, 160)
$l = New-Object System.Windows.Forms.Label
$l.Text = $env:STT_MD_PROMPT
$l.SetBounds(14, 12, 412, 64)
$t = New-Object System.Windows.Forms.TextBox
$t.UseSystemPasswordChar = $true
$t.SetBounds(14, 82, 412, 24)
$ok = New-Object System.Windows.Forms.Button
$ok.Text = 'Guardar'; $ok.DialogResult = 'OK'; $ok.SetBounds(246, 120, 86, 28)
$no = New-Object System.Windows.Forms.Button
$no.Text = 'Cancelar'; $no.DialogResult = 'Cancel'; $no.SetBounds(340, 120, 86, 28)
$f.Controls.AddRange(@($l, $t, $ok, $no))
$f.AcceptButton = $ok; $f.CancelButton = $no
$f.Add_Shown({ $f.Activate(); $t.Focus() })
if ($f.ShowDialog() -eq 'OK') { [Console]::Out.Write($t.Text.Trim()) }
"#;
    let prompt = format!(
        "Pega tu API key de {provider}. Se guarda en el Administrador de credenciales de Windows \
         y se usa para resumir las reuniones; nunca se escribe en config.toml."
    );
    let out = crate::windows::hidden("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", SCRIPT])
        .env("STT_MD_PROMPT", prompt)
        .output()
        .map_err(|e| eprintln!("[stt-md] could not ask for the key: {e}"))
        .ok()?;
    if !out.status.success() {
        eprintln!("[stt-md] the key dialog failed: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let key = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!key.is_empty()).then_some(key)
}

#[cfg(windows)]
pub fn show_message(title: &str, message: &str) {
    crate::windows::message_box(title, message, false);
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn ask_for_key(_provider: &str) -> Option<String> {
    None
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn show_message(title: &str, message: &str) {
    eprintln!("[{title}] {message}");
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
        // Other providers' keys are longer and carry more dashes.
        assert!(is_plausible_key(&format!("sk-or-v1-{}", "0a".repeat(32))));
        assert!(is_account("openrouter.ai") && is_account("gemini") && is_account("api.x.ai"));
        assert!(!is_account("") && !is_account("a b") && !is_account("x\"; delete-keychain"));
    }
}
