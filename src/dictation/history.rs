//! Every dictation, kept as one JSON line in the app's data folder. It is
//! separate from the meeting history: a dictation is not a note, and a
//! failed paste must still leave the text somewhere it can be copied from.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DictationEntry {
    pub id: String,
    pub at: DateTime<Local>,
    pub mode: String,
    /// The text that was (or would have been) pasted.
    pub text: String,
    /// Whisper's output with vocabulary and replacements, before cleanup.
    pub raw: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub window: String,
    pub duration_ms: u64,
    /// The model that cleaned the text; `None` when the raw text was used.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub audio: Option<PathBuf>,
}

pub struct HistoryStore {
    path: PathBuf,
}

/// Owner-only: what he dictates is nobody else's on a shared Mac, whatever
/// the umask or `STT_MD_HOME` says.
pub fn private_file() -> std::fs::OpenOptions {
    let mut o = std::fs::OpenOptions::new();
    o.create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o
}

impl HistoryStore {
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn append(&self, entry: &DictationEntry) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut line = serde_json::to_string(entry)?;
        line.push('\n');
        // A crash mid-write leaves a line without its newline; starting a
        // fresh one keeps this entry from being glued to it and skipped.
        if self.ends_torn() {
            line.insert(0, '\n');
        }
        let mut f = private_file()
            .append(true)
            .open(&self.path)
            .with_context(|| format!("could not open {}", self.path.display()))?;
        f.write_all(line.as_bytes())?;
        Ok(())
    }

    fn ends_torn(&self) -> bool {
        let Ok(mut f) = std::fs::File::open(&self.path) else {
            return false;
        };
        let mut last = [0u8];
        f.seek(SeekFrom::End(-1)).is_ok() && f.read_exact(&mut last).is_ok() && last[0] != b'\n'
    }

    /// Newest first. Lines that do not parse (a crash mid-write) are skipped
    /// rather than hiding the whole history.
    pub fn load(&self) -> Vec<DictationEntry> {
        let Ok(text) = std::fs::read_to_string(&self.path) else {
            return Vec::new();
        };
        let mut entries: Vec<DictationEntry> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        entries.sort_by(|a, b| b.at.cmp(&a.at));
        entries
    }

    pub fn get(&self, id: &str) -> Option<DictationEntry> {
        self.load().into_iter().find(|e| e.id == id)
    }

    /// Delete audio older than `keep_days` and drop the path from the
    /// entries; the text is kept forever.
    pub fn sweep_audio(&self, keep_days: u32, now: DateTime<Local>) -> Result<usize> {
        let mut entries = self.load();
        let cutoff = now - chrono::Duration::days(i64::from(keep_days));
        let mut removed = 0;
        for e in entries.iter_mut() {
            if e.at >= cutoff {
                continue;
            }
            if let Some(audio) = e.audio.take() {
                let _ = std::fs::remove_file(&audio);
                removed += 1;
            }
        }
        if removed > 0 {
            entries.reverse();
            let mut text = String::new();
            for e in &entries {
                text.push_str(&serde_json::to_string(e)?);
                text.push('\n');
            }
            let tmp = self.path.with_extension("jsonl.tmp");
            std::fs::write(&tmp, text)?;
            std::fs::rename(&tmp, &self.path)?;
        }
        Ok(removed)
    }
}

/// Entries whose text, raw text or app contain every word of `query`,
/// ignoring case.
pub fn search<'a>(entries: &'a [DictationEntry], query: &str) -> Vec<&'a DictationEntry> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    entries
        .iter()
        .filter(|e| {
            let hay = format!("{} {} {}", e.text, e.raw, e.app).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .collect()
}

pub fn new_id(at: DateTime<Local>) -> String {
    at.format("%Y%m%d-%H%M%S-%3f").to_string()
}

pub fn audio_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.wav"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn tmp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("stt-md-dict-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn entry(id: &str, at: DateTime<Local>, text: &str) -> DictationEntry {
        DictationEntry {
            id: id.into(),
            at,
            mode: "super".into(),
            text: text.into(),
            raw: text.to_lowercase(),
            app: "Editor de prueba".into(),
            window: String::new(),
            duration_ms: 12_000,
            model: None,
            audio: None,
        }
    }

    #[test]
    fn entries_come_back_newest_first_and_bad_lines_are_skipped() {
        let dir = tmp_dir("order");
        let store = HistoryStore::new(dir.join("history.jsonl"));
        let t0 = Local.with_ymd_and_hms(2030, 1, 2, 10, 0, 0).unwrap();
        store.append(&entry("a", t0, "Primero")).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join("history.jsonl"))
            .unwrap()
            .write_all(b"{broken\n")
            .unwrap();
        store.append(&entry("b", t0 + chrono::Duration::minutes(5), "Segundo")).unwrap();
        let all = store.load();
        assert_eq!(all.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["b", "a"]);
        assert_eq!(store.get("a").unwrap().text, "Primero");
        assert!(store.get("zzz").is_none());
    }

    #[test]
    fn a_torn_last_line_does_not_swallow_the_next_entry() {
        let dir = tmp_dir("torn");
        let path = dir.join("history.jsonl");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, b"{\"id\":\"half").unwrap();
        let store = HistoryStore::new(path);
        store.append(&entry("c", Local::now(), "Entero")).unwrap();
        assert_eq!(store.load().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), vec!["c"]);
    }

    #[test]
    fn a_missing_file_is_an_empty_history() {
        let store = HistoryStore::new(tmp_dir("missing").join("none.jsonl"));
        assert!(store.load().is_empty());
    }

    #[test]
    fn search_matches_all_words_in_text_raw_or_app() {
        let t = Local.with_ymd_and_hms(2030, 1, 2, 10, 0, 0).unwrap();
        let entries = vec![entry("a", t, "Reunión con Zorbix el martes"), entry("b", t, "Comprar pan")];
        assert_eq!(search(&entries, "zorbix MARTES").len(), 1);
        assert_eq!(search(&entries, "editor").len(), 2);
        assert_eq!(search(&entries, "").len(), 2);
        assert!(search(&entries, "nada").is_empty());
    }

    #[test]
    fn old_audio_is_swept_but_the_text_stays() {
        let dir = tmp_dir("sweep");
        let store = HistoryStore::new(dir.join("history.jsonl"));
        let now = Local.with_ymd_and_hms(2030, 3, 10, 12, 0, 0).unwrap();
        let old_wav = audio_path(&dir, "old");
        let new_wav = audio_path(&dir, "new");
        std::fs::write(&old_wav, b"x").unwrap();
        std::fs::write(&new_wav, b"x").unwrap();
        let mut old = entry("old", now - chrono::Duration::days(8), "Vieja");
        old.audio = Some(old_wav.clone());
        let mut new = entry("new", now - chrono::Duration::days(1), "Nueva");
        new.audio = Some(new_wav.clone());
        store.append(&old).unwrap();
        store.append(&new).unwrap();

        assert_eq!(store.sweep_audio(7, now).unwrap(), 1);
        assert!(!old_wav.exists());
        assert!(new_wav.exists());
        let all = store.load();
        assert_eq!(all.len(), 2);
        assert_eq!(store.get("old").unwrap().audio, None);
        assert_eq!(store.get("old").unwrap().text, "Vieja");
        assert_eq!(store.get("new").unwrap().audio, Some(new_wav));
        assert_eq!(store.sweep_audio(7, now).unwrap(), 0);
    }

    #[test]
    fn ids_sort_like_their_time() {
        let a = Local.with_ymd_and_hms(2030, 1, 2, 9, 59, 59).unwrap();
        let b = Local.with_ymd_and_hms(2030, 1, 2, 10, 0, 0).unwrap();
        assert!(new_id(a) < new_id(b));
    }
}
