//! Every dictation, kept in the app's data folder: one JSON line each in
//! `history.jsonl`, and its audio in `audio/` for a few days.
//!
//! A dictation is on record here before anything tries to paste it, so a
//! paste that fails, or a field that lost focus, never loses the text.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: String,
    pub at: DateTime<Local>,
    /// What was pasted.
    pub text: String,
    /// What whisper heard, before the cleanup and the replacements.
    pub raw: String,
    pub mode: String,
    /// Name of the app that was in front.
    #[serde(default)]
    pub app: String,
    /// Its bundle identifier, to find it again for «pegar de nuevo».
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    pub duration_ms: u64,
    /// File name inside `audio/`, while it is kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<String>,
    /// The model that cleaned the text; `None` when it is the raw transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How long that model took to answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polish_ms: Option<u64>,
    /// Whether ⌘V was sent; `false` means it was left on the pasteboard.
    #[serde(default)]
    pub pasted: bool,
}

/// How one model has done at cleaning dictations lately.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ModelStat {
    pub model: String,
    /// Dictations it cleaned.
    pub count: usize,
    pub median_ms: u64,
}

/// Per model, how many dictations it cleaned in the `days` before `now`
/// and the median time it took, fastest first. Dictations from before the
/// time was recorded are left out: they would count without a time.
pub fn model_stats(entries: &[Entry], now: DateTime<Local>, days: i64) -> Vec<ModelStat> {
    let since = now - chrono::Duration::days(days);
    let mut times: std::collections::BTreeMap<&str, Vec<u64>> = std::collections::BTreeMap::new();
    for entry in entries.iter().filter(|e| e.at > since && e.at <= now) {
        if let (Some(model), Some(ms)) = (&entry.model, entry.polish_ms) {
            times.entry(model).or_default().push(ms);
        }
    }
    let mut stats: Vec<ModelStat> = times
        .into_iter()
        .map(|(model, mut ms)| {
            ms.sort_unstable();
            let mid = ms.len() / 2;
            // An even count has two in the middle: their mean.
            let median_ms = if ms.len() % 2 == 1 { ms[mid] } else { (ms[mid - 1] + ms[mid]) / 2 };
            ModelStat { model: model.to_string(), count: ms.len(), median_ms }
        })
        .collect();
    stats.sort_by(|a, b| a.median_ms.cmp(&b.median_ms).then_with(|| a.model.cmp(&b.model)));
    stats
}

/// "2026-11-10-170500-123": sorts by time and names the audio file.
pub fn new_id(at: DateTime<Local>) -> String {
    at.format("%Y-%m-%d-%H%M%S-%3f").to_string()
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn file(&self) -> PathBuf {
        self.dir.join("history.jsonl")
    }

    pub fn audio_dir(&self) -> PathBuf {
        self.dir.join("audio")
    }

    pub fn audio_path(&self, id: &str) -> PathBuf {
        self.audio_dir().join(format!("{id}.wav"))
    }

    pub fn append(&self, entry: &Entry) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut line = serde_json::to_string(entry)?;
        line.push('\n');
        // One write per entry: two dictations finishing together must not
        // interleave their lines.
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.file())
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .with_context(|| format!("could not write {}", self.file().display()))
    }

    /// Newest first. Lines that do not parse (a write cut short by a crash)
    /// are skipped.
    pub fn load(&self) -> Vec<Entry> {
        // Lossy: a write cut short in the middle of an accented letter must
        // cost that one line, not every dictation in the file.
        let bytes = std::fs::read(self.file()).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let mut entries: Vec<Entry> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        entries.sort_by(|a, b| b.at.cmp(&a.at));
        entries
    }

    /// Deletes audio older than `keep_days`; the text stays in the history.
    /// Returns how many files went.
    pub fn sweep_audio(&self, keep_days: u32, now: SystemTime) -> usize {
        let Some(cutoff) = now.checked_sub(Duration::from_secs(u64::from(keep_days) * 24 * 3600)) else {
            return 0;
        };
        let Ok(files) = std::fs::read_dir(self.audio_dir()) else {
            return 0;
        };
        files
            .filter_map(|f| f.ok())
            .filter(|f| is_wav(&f.path()))
            .filter(|f| f.metadata().and_then(|m| m.modified()).is_ok_and(|modified| modified <= cutoff))
            .filter(|f| std::fs::remove_file(f.path()).is_ok())
            .count()
    }
}

fn is_wav(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "wav")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("stt-md-dictation-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn entry(minute: u32, text: &str) -> Entry {
        let at = Local.with_ymd_and_hms(2026, 11, 10, 17, minute, 0).unwrap();
        Entry {
            id: new_id(at),
            at,
            text: text.to_string(),
            raw: text.to_lowercase(),
            mode: "super".to_string(),
            app: "Notas".to_string(),
            bundle_id: Some("com.example.notas".to_string()),
            duration_ms: 31_200,
            audio: None,
            model: Some("modelo-de-prueba".to_string()),
            polish_ms: Some(900),
            pasted: true,
        }
    }

    #[test]
    fn entries_come_back_newest_first() {
        let store = Store::new(temp("order"));
        assert!(store.load().is_empty());
        for (minute, text) in [(5, "Primera."), (9, "Tercera."), (7, "Segunda.")] {
            store.append(&entry(minute, text)).unwrap();
        }
        let loaded = store.load();
        let texts: Vec<&str> = loaded.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, vec!["Tercera.", "Segunda.", "Primera."]);
        assert_eq!(loaded[2], entry(5, "Primera."));
        assert_eq!(loaded[0].id, "2026-11-10-170900-000");
        let _ = std::fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn text_with_newlines_and_quotes_is_one_line() {
        let store = Store::new(temp("lines"));
        let mut e = entry(1, "Uno.\n\nDos: \"tres\" — ñandú.");
        e.audio = Some("2026-11-10-170100-000.wav".into());
        e.model = None;
        e.pasted = false;
        store.append(&e).unwrap();
        assert_eq!(std::fs::read_to_string(store.file()).unwrap().lines().count(), 1);
        assert_eq!(store.load(), vec![e]);
        let _ = std::fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn a_broken_line_does_not_hide_the_rest() {
        let store = Store::new(temp("broken"));
        store.append(&entry(1, "Antes.")).unwrap();
        std::fs::OpenOptions::new()
            .append(true)
            .open(store.file())
            .unwrap()
            .write_all(b"{\"id\":\"cortada\",\"at\":\n")
            .unwrap();
        store.append(&entry(2, "Después.")).unwrap();
        assert_eq!(store.load().len(), 2);
        let _ = std::fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn an_entry_written_by_an_older_version_still_loads() {
        let store = Store::new(temp("old"));
        std::fs::create_dir_all(&store.dir).unwrap();
        std::fs::write(
            store.file(),
            "{\"id\":\"a\",\"at\":\"2026-11-10T17:05:00-03:00\",\"text\":\"Hola.\",\"raw\":\"hola\",\"mode\":\"voz\",\"duration_ms\":900}\n",
        )
        .unwrap();
        let loaded = store.load();
        assert_eq!(loaded.len(), 1);
        assert_eq!((loaded[0].app.as_str(), loaded[0].pasted, loaded[0].audio.clone()), ("", false, None));
        let _ = std::fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn old_audio_goes_and_the_text_stays() {
        let store = Store::new(temp("sweep"));
        std::fs::create_dir_all(store.audio_dir()).unwrap();
        let mut e = entry(1, "Hola.");
        e.audio = Some(format!("{}.wav", e.id));
        store.append(&e).unwrap();
        let audio = store.audio_path(&e.id);
        std::fs::write(&audio, b"RIFF").unwrap();
        std::fs::write(store.audio_dir().join("notas.txt"), b"x").unwrap();

        let now = SystemTime::now();
        assert_eq!(store.sweep_audio(7, now), 0);
        assert!(audio.exists());
        // Eight days later.
        let later = now + Duration::from_secs(8 * 24 * 3600);
        assert_eq!(store.sweep_audio(7, later), 1);
        assert!(!audio.exists());
        assert!(store.audio_dir().join("notas.txt").exists());
        assert_eq!(store.load().len(), 1);
        // Nothing to sweep, and a folder that is not there.
        assert_eq!(store.sweep_audio(7, later), 0);
        assert_eq!(Store::new(temp("none")).sweep_audio(7, later), 0);
        let _ = std::fs::remove_dir_all(&store.dir);
    }

    fn polished(days_ago: i64, model: Option<&str>, ms: Option<u64>) -> Entry {
        let now = Local.with_ymd_and_hms(2026, 11, 20, 12, 0, 0).unwrap();
        Entry {
            at: now - chrono::Duration::days(days_ago) - chrono::Duration::minutes(1),
            model: model.map(str::to_string),
            polish_ms: ms,
            ..entry(0, "Hola")
        }
    }

    #[test]
    fn the_summary_is_the_median_and_the_count_per_model_fastest_first() {
        let now = Local.with_ymd_and_hms(2026, 11, 20, 12, 0, 0).unwrap();
        let entries = vec![
            polished(0, Some("lento"), Some(3000)),
            polished(1, Some("lento"), Some(5000)),
            polished(2, Some("lento"), Some(4000)),
            polished(0, Some("rapido"), Some(700)),
            polished(3, Some("rapido"), Some(900)),
            // One slow answer does not move a median the way it moves a mean.
            polished(4, Some("rapido"), Some(9000)),
            polished(5, Some("rapido"), Some(800)),
            // Out: older than a week, raw text, and no time recorded.
            polished(7, Some("rapido"), Some(100)),
            polished(30, Some("viejo"), Some(100)),
            polished(0, None, None),
            polished(0, Some("sin-tiempo"), None),
        ];
        assert_eq!(
            model_stats(&entries, now, 7),
            vec![
                ModelStat { model: "rapido".into(), count: 4, median_ms: 850 },
                ModelStat { model: "lento".into(), count: 3, median_ms: 4000 },
            ]
        );
        assert!(model_stats(&[], now, 7).is_empty());
        assert_eq!(model_stats(&entries, now, 60).len(), 3);
    }

    #[test]
    fn an_entry_written_before_the_polish_time_existed_still_loads() {
        let line = r#"{"id":"2026-11-10-170500-000","at":"2026-11-10T17:05:00-03:00","text":"Hola.","raw":"hola",
            "mode":"super","duration_ms":1000,"model":"modelo-de-prueba","pasted":true}"#;
        let entry: Entry = serde_json::from_str(line).unwrap();
        assert_eq!((entry.model.as_deref(), entry.polish_ms), (Some("modelo-de-prueba"), None));
    }
}
