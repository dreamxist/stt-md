//! What the Mac does for the iPhone app, which only ever adds files to the
//! vault through the GitHub API: it publishes the vault's tags, which the
//! phone cannot read from there, and links the phone's meetings from their
//! daily note, which the phone never edits.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate, NaiveTime, TimeZone};
use walkdir::WalkDir;

use super::scanner::{self, VaultVocabulary};
use super::{daily_appender, expand_pattern};
use crate::config::Config;

/// Vault-relative path of the tag index the phone reads.
pub const VOCABULARY_INDEX: &str = ".stt-md/vocabulary.json";

static INDEX_WRITE: Mutex<()> = Mutex::new(());

/// Writes the vault's tags, sorted and deduplicated, to
/// `<vault>/.stt-md/vocabulary.json`. The vault syncs through git, so an
/// unchanged index is left alone. Returns whether the file was written.
pub fn publish_vocabulary(vault_root: &Path, vocab: &VaultVocabulary) -> Result<bool> {
    let tags: BTreeSet<&String> = vocab.frontmatter_tags.iter().chain(&vocab.inline_tags).collect();
    let json = serde_json::to_string_pretty(&serde_json::json!({ "tags": tags }))? + "\n";

    let path = vault_root.join(VOCABULARY_INDEX);
    let _guard = INDEX_WRITE.lock().unwrap_or_else(|e| e.into_inner());
    if fs::read_to_string(&path).is_ok_and(|current| current == json) {
        return Ok(false);
    }
    let dir = path.parent().context("el índice no tiene carpeta")?;
    fs::create_dir_all(dir).with_context(|| format!("no se pudo crear {}", dir.display()))?;
    // Through a temporary file, so git never picks up half an index.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &json).with_context(|| format!("no se pudo escribir {}", tmp.display()))?;
    fs::rename(&tmp, &path).with_context(|| format!("no se pudo escribir {}", path.display()))?;
    Ok(true)
}

/// A meeting note the phone uploaded, as its frontmatter describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhoneMeeting {
    pub path: PathBuf,
    pub stem: String,
    pub started_at: DateTime<Local>,
    pub title: String,
    pub duration_min: i64,
}

/// Reads a note as a phone meeting: `device: iphone` in its frontmatter, plus
/// the `date` and `time` that place it on a day. Anything else is `None`.
pub fn parse_phone_meeting(path: &Path, content: &str) -> Option<PhoneMeeting> {
    let fm = scanner::extract_frontmatter(content)?;
    let field = |key: &str| {
        fm.lines().find_map(|line| {
            let (k, v) = line.split_once(':')?;
            (k.trim() == key).then(|| unquote(v.trim()))
        })
    };
    if !field("device")?.eq_ignore_ascii_case("iphone") {
        return None;
    }
    let date = NaiveDate::parse_from_str(&field("date")?, "%Y-%m-%d").ok()?;
    let time = NaiveTime::parse_from_str(&field("time")?, "%H:%M").ok()?;
    let started_at = Local.from_local_datetime(&date.and_time(time)).earliest()?;
    let stem = path.file_stem()?.to_str()?.to_string();
    let title = field("title").filter(|t| !t.is_empty()).unwrap_or_else(|| stem.clone());
    let duration_min = field("duration_min").and_then(|d| d.parse().ok()).unwrap_or(1);
    Some(PhoneMeeting { path: path.to_path_buf(), stem, started_at, title, duration_min })
}

/// The phone's meeting notes under the meetings folder. The walk starts at
/// the part of `meetings_dir` before its first placeholder, so it reads the
/// meetings and not the whole vault.
pub fn find_phone_meetings(vault_root: &Path, meetings_dir: &str) -> Vec<PhoneMeeting> {
    let fixed = meetings_dir.split('{').next().unwrap_or_default();
    let fixed = if meetings_dir.contains('{') {
        fixed.rsplit_once('/').map_or("", |(dir, _)| dir)
    } else {
        fixed
    };
    let mut meetings: Vec<PhoneMeeting> = WalkDir::new(vault_root.join(fixed))
        .into_iter()
        .filter_entry(|e| !scanner::is_excluded(e.path()))
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("md"))
        .filter_map(|e| {
            let content = fs::read_to_string(e.path()).ok()?;
            parse_phone_meeting(e.path(), &content)
        })
        .collect();
    meetings.sort_by_key(|m| (m.started_at, m.stem.clone()));
    meetings
}

/// Adds each phone meeting to its day's daily note, the same line the Mac
/// writes for its own, unless the daily already links to it. Never touches
/// the meeting notes. Returns the meetings it linked.
pub fn link_phone_meetings(
    vault_root: &Path,
    meetings_dir: &str,
    daily_note: &str,
    daily_template: Option<&str>,
) -> Result<Vec<PhoneMeeting>> {
    let mut linked = Vec::new();
    for meeting in find_phone_meetings(vault_root, meetings_dir) {
        let written = daily_appender::append_meeting_link_once(
            vault_root,
            &expand_pattern(daily_note, &meeting.started_at),
            daily_template,
            meeting.started_at,
            &meeting.title,
            &meeting.stem,
            meeting.duration_min,
        )
        .with_context(|| format!("no se pudo enlazar {}", meeting.path.display()))?;
        if written.is_some() {
            linked.push(meeting);
        }
    }
    Ok(linked)
}

/// What one pass of [`sync_vault`] did.
#[derive(Debug, Default)]
pub struct SyncReport {
    pub tags: usize,
    pub index_written: bool,
    pub linked: Vec<PhoneMeeting>,
}

/// Scans the vault, publishes its tags and links the phone's meetings. The
/// app runs it now and then; `stt-md sync-vault` runs it once.
pub fn sync_vault(cfg: &Config) -> Result<SyncReport> {
    let vault_root = cfg.vault_root.as_path();
    let vocab = scanner::scan_vault(vault_root)?;
    let index_written = publish_vocabulary(vault_root, &vocab)?;
    let daily_template = cfg
        .daily_template
        .as_deref()
        .and_then(|rel| fs::read_to_string(vault_root.join(rel)).ok());
    let linked = link_phone_meetings(
        vault_root,
        &cfg.meetings_dir,
        &cfg.daily_note,
        daily_template.as_deref(),
    )?;
    let tags = vocab.frontmatter_tags.union(&vocab.inline_tags).count();
    Ok(SyncReport { tags, index_written, linked })
}

fn unquote(value: &str) -> String {
    if let Some(inner) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        inner.replace("\\\"", "\"").replace("\\\\", "\\")
    } else if let Some(inner) = value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')) {
        inner.replace("''", "'")
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MEETINGS: &str = "journey/{year}/{month}/semana-{week}/meetings";
    const DAILY: &str = "journey/{year}/{month}/semana-{week}/{date}.md";

    fn vault(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("stt-md-phone-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn put(root: &Path, rel: &str, content: &str) -> PathBuf {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn phone_note(title: &str, time: &str) -> String {
        format!(
            "---\ndate: 2026-12-02\nday: miércoles\ntime: {time}\ntitle: {}\nduration_min: 25\n\
             tags: [meeting]\npeople: []\naudio: x.m4a\ntype: meeting\nsource: stt-md\n\
             device: iphone\n---\n\n# {title}\n",
            super::super::meeting_writer::yaml_quote(title)
        )
    }

    #[test]
    fn the_index_lists_every_tag_once_sorted_and_is_rewritten_only_on_change() {
        let root = vault("index");
        let mut vocab = VaultVocabulary::default();
        vocab.frontmatter_tags.extend(["meeting".to_string(), "proyecto-x".to_string()]);
        vocab.inline_tags.extend(["ideas".to_string(), "meeting".to_string()]);

        assert!(publish_vocabulary(&root, &vocab).unwrap());
        let text = fs::read_to_string(root.join(VOCABULARY_INDEX)).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json, serde_json::json!({ "tags": ["ideas", "meeting", "proyecto-x"] }));
        assert!(!root.join(".stt-md/vocabulary.json.tmp").exists());

        let modified = fs::metadata(root.join(VOCABULARY_INDEX)).unwrap().modified().unwrap();
        assert!(!publish_vocabulary(&root, &vocab).unwrap());
        assert_eq!(fs::metadata(root.join(VOCABULARY_INDEX)).unwrap().modified().unwrap(), modified);

        vocab.inline_tags.insert("nuevo".to_string());
        assert!(publish_vocabulary(&root, &vocab).unwrap());
        assert!(fs::read_to_string(root.join(VOCABULARY_INDEX)).unwrap().contains("\"nuevo\""));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_phone_note_is_read_from_its_frontmatter() {
        let path = Path::new("/v/journey/2026/12/semana-49/meetings/2026-12-02-1030-sync.md");
        let m = parse_phone_meeting(path, &phone_note("Sync: \"roadmap\"", "10:30")).unwrap();
        assert_eq!(m.stem, "2026-12-02-1030-sync");
        assert_eq!(m.title, "Sync: \"roadmap\"");
        assert_eq!(m.duration_min, 25);
        assert_eq!(m.started_at, Local.with_ymd_and_hms(2026, 12, 2, 10, 30, 0).unwrap());

        let mac = phone_note("Mac", "10:30").replace("device: iphone\n", "");
        assert_eq!(parse_phone_meeting(path, &mac), None);
        let no_time = phone_note("Sin hora", "10:30").replace("time: 10:30\n", "");
        assert_eq!(parse_phone_meeting(path, &no_time), None);
        assert_eq!(parse_phone_meeting(path, "device: iphone\nsin frontmatter"), None);
    }

    #[test]
    fn phone_meetings_are_linked_from_their_daily_once_and_the_notes_stay_untouched() {
        let root = vault("link");
        let week = "journey/2026/12/semana-49";
        let phone = put(&root, &format!("{week}/meetings/2026-12-02-1030-sync.md"), &phone_note("Sync", "10:30"));
        let before = fs::read_to_string(&phone).unwrap();
        // The Mac's own meeting is linked by the pipeline, not by this.
        put(
            &root,
            &format!("{week}/meetings/2026-12-02-0900-mac.md"),
            &phone_note("Mac", "09:00").replace("device: iphone\n", ""),
        );
        // Already linked by hand: left as it is.
        put(&root, &format!("{week}/meetings/2026-12-02-1500-ya.md"), &phone_note("Ya", "15:00"));
        let daily = put(
            &root,
            &format!("{week}/2026-12-02.md"),
            "# 2026-12-02\n\n## 🤖 Agent Log\n\n- 15:00 — [[2026-12-02-1500-ya|Ya]] (25m)\n\n## Notas\n",
        );
        // Outside the meetings folders and in the archive: not looked at.
        put(&root, "9-archive/2026-12-02-1100-viejo.md", &phone_note("Viejo", "11:00"));
        put(&root, "otros/2026-12-02-1200-otro.md", &phone_note("Otro", "12:00"));

        let linked = link_phone_meetings(&root, MEETINGS, DAILY, None).unwrap();
        assert_eq!(linked.iter().map(|m| m.stem.as_str()).collect::<Vec<_>>(), ["2026-12-02-1030-sync"]);

        let content = fs::read_to_string(&daily).unwrap();
        let line = "- 10:30 — [[2026-12-02-1030-sync|Sync]] (25m) — `stt-md`";
        assert_eq!(content.matches(line).count(), 1);
        assert!(content.find(line).unwrap() < content.find("## Notas").unwrap());
        assert_eq!(content.matches("2026-12-02-1500-ya").count(), 1);
        assert!(!content.contains("mac") && !content.contains("viejo") && !content.contains("otro"));
        assert_eq!(fs::read_to_string(&phone).unwrap(), before);

        assert!(link_phone_meetings(&root, MEETINGS, DAILY, None).unwrap().is_empty());
        assert_eq!(fs::read_to_string(&daily).unwrap(), content);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_daily_is_created_for_a_phone_meeting() {
        let root = vault("newdaily");
        put(&root, "journey/2026/12/semana-49/meetings/2026-12-02-1030-sync.md", &phone_note("Sync", "10:30"));
        let linked = link_phone_meetings(&root, MEETINGS, DAILY, Some("# {{date:YYYY-MM-DD}}\n")).unwrap();
        assert_eq!(linked.len(), 1);
        let content = fs::read_to_string(root.join("journey/2026/12/semana-49/2026-12-02.md")).unwrap();
        assert!(content.starts_with("# 2026-12-02\n"));
        assert!(content.contains("[[2026-12-02-1030-sync|Sync]] (25m)"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_vault_without_meetings_links_nothing() {
        let root = vault("empty");
        assert!(link_phone_meetings(&root, MEETINGS, DAILY, None).unwrap().is_empty());
        assert!(find_phone_meetings(&root, "meetings").is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
