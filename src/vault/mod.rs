pub mod daily_appender;
pub mod meeting_writer;
pub mod phone;
pub mod scanner;
pub mod simple_writer;

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Local};
use std::path::{Path, PathBuf};

/// Folder, next to a vault's meeting notes, where their screen recordings go.
pub const ATTACHMENTS_DIR: &str = "attachments";

/// Moves a screen recording into `dest_dir`, keeping its file name, and
/// returns where it ended up. Moved rather than copied: a meeting's video is
/// the heaviest thing it leaves, and two copies would double it.
///
/// A retried job finds the video already moved by the earlier attempt; that
/// counts as placed, so the retry still links it.
pub fn place_video(src: &Path, dest_dir: &Path) -> Result<PathBuf> {
    let name = src.file_name().context("el video no tiene nombre de archivo")?;
    let dest = dest_dir.join(name);
    if !src.exists() && dest.exists() {
        return Ok(dest);
    }
    std::fs::create_dir_all(dest_dir)
        .with_context(|| format!("no se pudo crear {}", dest_dir.display()))?;
    if std::fs::rename(src, &dest).is_err() {
        // Another volume (an external vault): rename can't cross it.
        std::fs::copy(src, &dest)
            .with_context(|| format!("no se pudo copiar el video a {}", dest.display()))?;
        std::fs::remove_file(src)?;
    }
    Ok(dest)
}

/// Expands `{year}`, `{month}`, `{week}` (ISO, 2 dígitos) and `{date}`
/// placeholders in a vault-relative path pattern.
pub fn expand_pattern(pattern: &str, dt: &DateTime<Local>) -> String {
    pattern
        .replace("{year}", &dt.format("%Y").to_string())
        .replace("{month}", &dt.format("%m").to_string())
        .replace("{week}", &format!("{:02}", dt.iso_week().week()))
        .replace("{date}", &dt.format("%Y-%m-%d").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn a_video_moves_next_to_the_notes_and_a_retry_finds_it_there() {
        let root = std::env::temp_dir().join(format!("stt-md-video-{}", std::process::id()));
        let recordings = root.join("recordings");
        std::fs::create_dir_all(&recordings).unwrap();
        let src = recordings.join("2026-11-27-101500.mp4");
        std::fs::write(&src, b"mp4").unwrap();
        let dest_dir = root.join("vault/meetings/attachments");

        let placed = place_video(&src, &dest_dir).unwrap();
        assert_eq!(placed, dest_dir.join("2026-11-27-101500.mp4"));
        assert!(!src.exists());
        assert_eq!(std::fs::read(&placed).unwrap(), b"mp4");

        assert_eq!(place_video(&src, &dest_dir).unwrap(), placed);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_video_that_is_nowhere_is_an_error() {
        let root = std::env::temp_dir().join(format!("stt-md-novideo-{}", std::process::id()));
        assert!(place_video(&root.join("gone.mp4"), &root.join("attachments")).is_err());
    }

    #[test]
    fn expand_pattern_replaces_all_placeholders() {
        // 2026-04-27 fue lunes de la semana ISO 18.
        let dt = Local.with_ymd_and_hms(2026, 4, 27, 10, 0, 0).unwrap();
        assert_eq!(
            expand_pattern("journey/{year}/{month}/semana-{week}/meetings", &dt),
            "journey/2026/04/semana-18/meetings"
        );
        assert_eq!(
            expand_pattern("2-calendar/{year}/{month}/{date}.md", &dt),
            "2-calendar/2026/04/2026-04-27.md"
        );
        assert_eq!(expand_pattern("sin-placeholders", &dt), "sin-placeholders");
    }
}
