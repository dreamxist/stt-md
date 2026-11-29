//! What the window lists in full: every note the app wrote and every
//! recording still in its folder.
//!
//! The history file only knows the notes written since it exists, so the
//! notes folder is searched too: a note says it is ours in its front matter.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use std::collections::{BTreeMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::history::{self, HistoryEntry};

/// The front matter of our notes fits well inside this.
const HEAD_BYTES: u64 = 4096;

/// The value of `key` in the note's front matter, without its quotes.
pub fn field(note: &str, key: &str) -> Option<String> {
    let mut lines = note.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let value = lines
        .take_while(|l| l.trim() != "---")
        .find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?
        .trim();
    let value = match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(quoted) => quoted.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => value.to_string(),
    };
    (!value.is_empty()).then_some(value)
}

/// Every note that still exists, newest first: the ones in the history file
/// and the ones found under `notes_root` that it does not know.
pub fn notes(history_file: &Path, notes_root: &Path) -> Vec<HistoryEntry> {
    let mut all = history::all_in(history_file);
    let mut known: HashSet<PathBuf> = all.iter().map(|e| e.note_path.clone()).collect();
    for entry in walkdir::WalkDir::new(notes_root)
        .into_iter()
        // Obsidian's own folders and its trash.
        .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        if !entry.file_type().is_file() || path.extension().is_none_or(|x| x != "md") {
            continue;
        }
        if known.contains(path) {
            continue;
        }
        if let Some(found) = read_note(path) {
            known.insert(found.note_path.clone());
            all.push(found);
        }
    }
    all.sort_by(|a, b| b.at.cmp(&a.at));
    all
}

fn read_note(path: &Path) -> Option<HistoryEntry> {
    let mut head = Vec::new();
    std::fs::File::open(path).ok()?.take(HEAD_BYTES).read_to_end(&mut head).ok()?;
    entry_of(&String::from_utf8_lossy(&head), path)
}

fn entry_of(head: &str, path: &Path) -> Option<HistoryEntry> {
    if field(head, "source")? != "stt-md" {
        return None;
    }
    let date = NaiveDate::parse_from_str(&field(head, "date")?, "%Y-%m-%d").ok()?;
    let time = field(head, "time")
        .and_then(|t| NaiveTime::parse_from_str(&t, "%H:%M").ok())
        .unwrap_or(NaiveTime::MIN);
    Some(HistoryEntry {
        at: Local.from_local_datetime(&date.and_time(time)).earliest()?,
        title: field(head, "title")
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()))?,
        note_path: path.to_path_buf(),
        duration_min: field(head, "duration_min").and_then(|d| d.parse().ok()).unwrap_or(0),
        model: field(head, "summary_model"),
    })
}

/// One meeting's files in the recordings folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    /// When the capture started, read from the file names.
    pub at: DateTime<Local>,
    /// The microphone track first, as the file to show for the meeting.
    pub files: Vec<PathBuf>,
    pub bytes: u64,
    /// Length of the audio; `None` while it is being written or unreadable.
    pub secs: Option<u64>,
    pub video: bool,
}

/// The recordings in `dir`, newest first. Files are named after the second
/// the capture started: `<stamp>.wav`, `<stamp>-mic.wav`, `<stamp>-sys.wav`
/// and `<stamp>.mp4` belong to the same meeting.
pub fn recordings(dir: &Path) -> Vec<Recording> {
    let mut groups: BTreeMap<NaiveDateTime, Vec<PathBuf>> = BTreeMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().filter_map(|e| e.ok()) {
        let path = entry.path();
        if let Some(at) = path.file_name().and_then(|n| stamp_of(&n.to_string_lossy())) {
            groups.entry(at).or_default().push(path);
        }
    }
    groups
        .into_iter()
        .rev()
        .filter_map(|(at, mut files)| {
            files.sort_by_key(|p| track_order(p));
            let audio = files.iter().find(|p| p.extension().is_some_and(|x| x == "wav"));
            Some(Recording {
                at: Local.from_local_datetime(&at).earliest()?,
                bytes: files.iter().filter_map(|p| p.metadata().ok()).map(|m| m.len()).sum(),
                secs: audio.and_then(|p| wav_secs(p)),
                video: files.iter().any(|p| p.extension().is_some_and(|x| x == "mp4")),
                files,
            })
        })
        .collect()
}

fn stamp_of(name: &str) -> Option<NaiveDateTime> {
    let (stem, ext) = name.rsplit_once('.')?;
    if !matches!(ext, "wav" | "mp4") {
        return None;
    }
    let stamp = stem.strip_suffix("-mic").or_else(|| stem.strip_suffix("-sys")).unwrap_or(stem);
    NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d-%H%M%S").ok()
}

fn track_order(path: &Path) -> u8 {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name {
        n if n.ends_with("-mic.wav") => 0,
        n if n.ends_with("-sys.wav") => 2,
        n if n.ends_with(".wav") => 1,
        _ => 3,
    }
}

fn wav_secs(path: &Path) -> Option<u64> {
    let reader = hound::WavReader::open(path).ok()?;
    let rate = reader.spec().sample_rate;
    let frames = reader.duration();
    (rate > 0 && frames > 0).then(|| u64::from(frames) / u64::from(rate))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("stt-md-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const NOTE: &str = "---\ndate: 2026-03-04\ntime: 09:30\ntitle: \"Plan: \\\"fase\\\" dos\"\nduration_min: 41\naudio: 2026-03-04-093002-mic.wav\ntype: meeting\nsource: stt-md\nsummary_model: local\n---\n\n# Plan\n";

    #[test]
    fn front_matter_fields_are_read_without_their_quotes() {
        assert_eq!(field(NOTE, "title").as_deref(), Some("Plan: \"fase\" dos"));
        assert_eq!(field(NOTE, "audio").as_deref(), Some("2026-03-04-093002-mic.wav"));
        // `audio_sys` starts with `audio` and is another field.
        assert_eq!(field("---\naudio_sys: b.wav\n---\n", "audio"), None);
        assert_eq!(field(NOTE, "video"), None);
        assert_eq!(field("# sin front matter\nsource: stt-md\n", "source"), None);
        // Past the front matter it is the note's text.
        assert_eq!(field("---\ndate: 2026-03-04\n---\nsource: stt-md\n", "source"), None);
    }

    #[test]
    fn notes_the_history_does_not_know_are_found_in_the_folder() {
        let root = scratch("notes");
        let meetings = root.join("2026/03/meetings");
        std::fs::create_dir_all(&meetings).unwrap();
        std::fs::create_dir_all(root.join(".trash")).unwrap();
        let old = meetings.join("plan.md");
        std::fs::write(&old, NOTE).unwrap();
        std::fs::write(root.join(".trash/borrada.md"), NOTE).unwrap();
        std::fs::write(meetings.join("ajena.md"), "---\ndate: 2026-03-05\n---\n# otra cosa\n").unwrap();
        std::fs::write(meetings.join("suelta.md"), "sin front matter").unwrap();

        let known = meetings.join("conocida.md");
        std::fs::write(&known, NOTE.replace("2026-03-04", "2026-03-06")).unwrap();
        let file = root.join("history.jsonl");
        let at = Local.with_ymd_and_hms(2026, 3, 6, 9, 30, 12).unwrap();
        history::append_to(
            &file,
            &HistoryEntry { at, title: "Conocida".into(), note_path: known.clone(), duration_min: 7, model: None },
        );

        let all = notes(&file, &root);
        let titles: Vec<&str> = all.iter().map(|e| e.title.as_str()).collect();
        // Newest first; the note in the history keeps what the history says.
        assert_eq!(titles, vec!["Conocida", "Plan: \"fase\" dos"]);
        assert_eq!(all[0].at, at);
        assert_eq!(all[1].note_path, old);
        assert_eq!(all[1].duration_min, 41);
        assert_eq!(all[1].at, Local.with_ymd_and_hms(2026, 3, 4, 9, 30, 0).unwrap());
        assert_eq!(all[1].model.as_deref(), Some("local"));
        assert!(notes(&root.join("nada.jsonl"), &root.join("nada")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_files_of_a_meeting_are_one_recording() {
        let dir = scratch("recordings");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 8000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(dir.join("2026-03-04-093002-mic.wav"), spec).unwrap();
        for _ in 0..(8000 * 3) {
            writer.write_sample(0i16).unwrap();
        }
        writer.finalize().unwrap();
        std::fs::write(dir.join("2026-03-04-093002-sys.wav"), b"").unwrap();
        std::fs::write(dir.join("2026-03-04-093002.mp4"), b"1234").unwrap();
        std::fs::write(dir.join("2026-03-05-180000.wav"), b"").unwrap();
        std::fs::write(dir.join("notas.txt"), b"").unwrap();
        std::fs::write(dir.join("sin-fecha-mic.wav"), b"").unwrap();

        let all = recordings(&dir);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].at, Local.with_ymd_and_hms(2026, 3, 5, 18, 0, 0).unwrap());
        assert!(!all[0].video);
        // An empty file is a recording still being written, or a broken one.
        assert_eq!(all[0].secs, None);
        let names: Vec<String> =
            all[1].files.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, vec!["2026-03-04-093002-mic.wav", "2026-03-04-093002-sys.wav", "2026-03-04-093002.mp4"]);
        assert!(all[1].video);
        assert_eq!(all[1].secs, Some(3));
        assert_eq!(all[1].bytes, 44 + 8000 * 3 * 2 + 4);
        assert!(recordings(&dir.join("nada")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
