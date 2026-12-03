//! Commits what a meeting left in a vault kept in git, and pushes it.
//!
//! The iPhone app commits its notes through the GitHub API; without this the
//! notes written on a computer stayed on its disk until somebody committed
//! them by hand.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// Which computer the commit says the note came from, as the iPhone app's
/// commits say `(stt-md iPhone)`.
const DEVICE: &str = if cfg!(target_os = "macos") {
    "Mac"
} else if cfg!(windows) {
    "Windows"
} else {
    "desktop"
};

pub fn commit_message(title: &str) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("meeting: {title} (stt-md {DEVICE})")
}

/// Commits `files` alone, whatever else is staged or dirty in the vault, and
/// pushes the branch. A retry that finds them already committed still
/// pushes, so a push that failed before goes out now. When the remote moved
/// ahead (the iPhone uploaded a note meanwhile) the branch is rebased on it
/// once and pushed again.
///
/// Returns whether a new commit was made.
pub fn commit_and_push(vault_root: &Path, files: &[&Path], message: &str) -> Result<bool> {
    git(vault_root, &["rev-parse", "--is-inside-work-tree"])
        .with_context(|| format!("{} no es un repositorio git", vault_root.display()))?;
    let rel: Vec<String> = files
        .iter()
        .map(|f| f.strip_prefix(vault_root).unwrap_or(f).to_string_lossy().into_owned())
        .collect();
    let rel: Vec<&str> = rel.iter().map(String::as_str).collect();

    git(vault_root, &[&["add", "--"][..], &rel].concat())?;
    let unchanged = git(vault_root, &[&["diff", "--cached", "--quiet", "--"][..], &rel].concat()).is_ok();
    if !unchanged {
        git(vault_root, &[&["commit", "--quiet", "-m", message, "--only", "--"][..], &rel].concat())?;
    }
    push(vault_root)?;
    Ok(!unchanged)
}

fn push(vault_root: &Path) -> Result<()> {
    if git(vault_root, &["push", "--quiet"]).is_ok() {
        return Ok(());
    }
    if let Err(e) = git(vault_root, &["pull", "--rebase", "--autostash", "--quiet"]) {
        let _ = git(vault_root, &["rebase", "--abort"]);
        return Err(e.context("no se pudo traer lo nuevo del remoto; el commit quedó local"));
    }
    git(vault_root, &["push", "--quiet"]).context("no se pudo hacer push; el commit quedó local")
}

fn git(dir: &Path, args: &[&str]) -> Result<()> {
    let out = command()
        .arg("-C")
        .arg(dir)
        .args(args)
        // A GUI app has no terminal to answer a password prompt on: fail
        // instead of hanging the job queue.
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .context("no se pudo ejecutar git")?;
    if out.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let reason = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("sin detalle");
    bail!("git {} falló: {}", args.first().copied().unwrap_or_default(), reason.trim())
}

#[cfg(windows)]
fn command() -> Command {
    crate::windows::hidden("git")
}

#[cfg(not(windows))]
fn command() -> Command {
    Command::new("git")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sh(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn clone(remote: &Path, dir: &Path) {
        let out = Command::new("git").arg("clone").arg("-q").arg(remote).arg(dir).output().unwrap();
        assert!(out.status.success());
        sh(dir, &["config", "user.name", "stt-md test"]);
        sh(dir, &["config", "user.email", "test@stt-md.invalid"]);
        sh(dir, &["config", "commit.gpgsign", "false"]);
    }

    /// A bare remote with one commit on `main`, and a clone of it.
    fn vault(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("stt-md-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let remote = root.join("remote.git");
        std::fs::create_dir_all(&remote).unwrap();
        sh(&remote, &["init", "-q", "--bare", "-b", "main"]);
        let seed = root.join("seed");
        clone(&remote, &seed);
        std::fs::write(seed.join("README.md"), "vault\n").unwrap();
        sh(&seed, &["add", "README.md"]);
        sh(&seed, &["commit", "-q", "-m", "init"]);
        sh(&seed, &["push", "-q", "origin", "HEAD:main"]);
        let local = root.join("local");
        clone(&remote, &local);
        (root, local)
    }

    fn put(dir: &Path, rel: &str, content: &str) -> PathBuf {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn the_message_reads_like_the_iphone_one_on_a_single_line() {
        assert_eq!(
            commit_message("Demo de\n arquitectura   agéntica"),
            format!("meeting: Demo de arquitectura agéntica (stt-md {DEVICE})")
        );
    }

    #[test]
    fn the_note_and_its_daily_are_committed_alone_and_pushed() {
        let (root, local) = vault("alone");
        let note = put(&local, "meetings/2026-12-03-0934-compliance.md", "# Compliance\n");
        let daily = put(&local, "daily/2026-12-03.md", "- [[2026-12-03-0934-compliance]]\n");
        put(&local, "borrador.md", "a medio escribir\n");

        assert!(commit_and_push(&local, &[&note, &daily], "meeting: Compliance").unwrap());

        let remote = root.join("remote.git");
        assert_eq!(sh(&remote, &["log", "-1", "--format=%s", "main"]), "meeting: Compliance");
        let files = sh(&remote, &["show", "--name-only", "--format=", "main"]);
        assert_eq!(files.lines().collect::<Vec<_>>(), ["daily/2026-12-03.md", "meetings/2026-12-03-0934-compliance.md"]);
        assert_eq!(sh(&local, &["status", "--porcelain"]), "?? borrador.md");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_remote_that_moved_ahead_is_rebased_on_before_pushing() {
        let (root, local) = vault("ahead");
        let phone = root.join("phone");
        clone(&root.join("remote.git"), &phone);
        put(&phone, "meetings/2026-12-03-0955-nota-rapida.md", "# Nota rápida\n");
        sh(&phone, &["add", "."]);
        sh(&phone, &["commit", "-q", "-m", "meeting: Nota rápida (stt-md iPhone)"]);
        sh(&phone, &["push", "-q"]);

        let note = put(&local, "meetings/2026-12-03-1006-demo.md", "# Demo\n");
        assert!(commit_and_push(&local, &[&note], "meeting: Demo").unwrap());

        let log = sh(&root.join("remote.git"), &["log", "--format=%s", "main"]);
        assert_eq!(log.lines().collect::<Vec<_>>(), ["meeting: Demo", "meeting: Nota rápida (stt-md iPhone)", "init"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_retry_commits_nothing_new_but_pushes_what_was_left_behind() {
        let (root, local) = vault("retry");
        let note = put(&local, "meetings/n.md", "# N\n");
        sh(&local, &["add", "."]);
        sh(&local, &["commit", "-q", "-m", "meeting: N"]);

        assert!(!commit_and_push(&local, &[&note], "meeting: N").unwrap());
        assert_eq!(sh(&root.join("remote.git"), &["log", "-1", "--format=%s", "main"]), "meeting: N");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_outside_git_is_an_error() {
        let dir = std::env::temp_dir().join(format!("stt-md-nogit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let note = put(&dir, "n.md", "# N\n");
        let err = commit_and_push(&dir, &[&note], "meeting: N").unwrap_err();
        assert!(format!("{err:#}").contains("no es un repositorio git"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
