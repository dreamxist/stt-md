use anyhow::Result;
use chrono::{DateTime, Datelike, Local};
use std::fs;
use std::path::{Path, PathBuf};

use crate::llm::MeetingSummary;
use crate::transcription::TranscriptSegment;

/// Writes the full meeting markdown into `<vault>/<meetings_dir_rel>/`.
/// Returns the absolute path and the file stem (basename without `.md`),
/// which the daily appender uses to build the wikilink.
pub struct WrittenMeeting {
    pub absolute_path: PathBuf,
    pub stem: String,
}

/// What a note records besides the summary: where its tracks live, whether
/// one of them let us down, and the calendar event it belongs to.
pub struct NoteContext<'a> {
    pub mic_path: &'a Path,
    pub sys_path: Option<&'a Path>,
    /// Set when a track dropped out, so the note can say so before anyone
    /// reads a summary drawn from half the audio.
    pub warning: Option<&'a str>,
    /// Title of the calendar event that was on when the recording started.
    pub event: Option<&'a str>,
    /// Vault-relative path of the screen recording, embedded in the note.
    pub video: Option<&'a str>,
}

pub fn write_meeting(
    vault_root: &Path,
    meetings_dir_rel: &str,
    started_at: DateTime<Local>,
    summary: &MeetingSummary,
    segments: &[TranscriptSegment],
    duration_min: i64,
    context: &NoteContext<'_>,
) -> Result<WrittenMeeting> {
    let NoteContext {
        mic_path: audio_path,
        sys_path: audio_sys_path,
        warning: audio_warning,
        event,
        video,
    } = *context;
    let slug = slugify(&summary.title);
    let meetings_dir = vault_root.join(meetings_dir_rel);
    fs::create_dir_all(&meetings_dir)?;

    let stem = format!("{}-{}", started_at.format("%Y-%m-%d-%H%M"), slug);
    let filename = format!("{stem}.md");
    let path = meetings_dir.join(&filename);

    let audio_filename = audio_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut body = String::new();
    body.push_str("---\n");
    body.push_str(&format!("date: {}\n", started_at.format("%Y-%m-%d")));
    body.push_str(&format!("day: {}\n", day_name_es(&started_at)));
    body.push_str(&format!("time: {}\n", started_at.format("%H:%M")));
    body.push_str(&format!("title: {}\n", yaml_quote(&summary.title)));
    body.push_str(&format!("duration_min: {duration_min}\n"));
    body.push_str(&format!("tags: {}\n", format_tags_yaml(&summary.tags)));
    body.push_str(&format!("people: {}\n", format_list_yaml(&summary.people)));
    if let Some(link) = &summary.project_wikilink {
        body.push_str(&format!("project: \"{link}\"\n"));
    }
    if let Some(area) = &summary.area {
        body.push_str(&format!("area: {}\n", yaml_quote(area)));
    }
    if let Some(event) = event {
        body.push_str(&format!("event: {}\n", yaml_quote(event)));
    }
    if !audio_filename.is_empty() {
        body.push_str(&format!("audio: {audio_filename}\n"));
    }
    if let Some(sys_name) = audio_sys_path.and_then(|p| p.file_name()) {
        body.push_str(&format!("audio_sys: {}\n", sys_name.to_string_lossy()));
    }
    if let Some(warning) = audio_warning {
        body.push_str(&format!("audio_warning: {}\n", yaml_quote(warning)));
    }
    if let Some(video) = video {
        body.push_str(&format!("video: {}\n", yaml_quote(video)));
    }
    body.push_str("type: meeting\n");
    body.push_str("source: stt-md\n");
    if let Some(model) = &summary.model {
        body.push_str(&format!("summary_model: {model}\n"));
    }
    body.push_str("---\n\n");

    body.push_str(&format!("# {}\n\n", summary.title));

    // Above the summary on purpose: a note built on half the audio has to say
    // so before anyone reads conclusions drawn from it.
    if let Some(warning) = audio_warning {
        body.push_str(&format!("> ⚠️ {warning}\n\n"));
    }

    body.push_str("## Resumen\n\n");
    body.push_str(summary.summary_md.trim());
    body.push_str("\n\n");

    if !summary.decisions.is_empty() {
        body.push_str("## Decisiones\n\n");
        for d in &summary.decisions {
            body.push_str(&format!("- {d}\n"));
        }
        body.push('\n');
    }

    if !summary.action_items.is_empty() {
        body.push_str("## Action items\n\n");
        for a in &summary.action_items {
            let who = a
                .who
                .as_deref()
                .map(|w| format!("@{w} — "))
                .unwrap_or_default();
            let deadline = a
                .deadline
                .as_deref()
                .map(|d| format!(" *(deadline: {d})*"))
                .unwrap_or_default();
            body.push_str(&format!("- [ ] {who}{}{deadline}\n", a.task));
        }
        body.push('\n');
    }

    if let Some(video) = video {
        body.push_str(&format!("## Video\n\n![[{video}]]\n\n"));
    }

    if !summary.people.is_empty() {
        body.push_str("## Personas\n\n");
        for p in &summary.people {
            body.push_str(&format!("- [[{p}]]\n"));
        }
        body.push('\n');
    }

    body.push_str("## Transcripción\n\n");
    body.push_str("<details>\n<summary>Ver transcripción completa</summary>\n\n");
    for s in segments {
        body.push_str(&format_segment_line(s));
    }
    body.push_str("\n</details>\n");

    fs::write(&path, body)?;

    Ok(WrittenMeeting {
        absolute_path: path,
        stem,
    })
}

/// One transcript line: `[MM:SS] **yo:** texto` when the segment carries a
/// speaker, plain `[MM:SS] texto` otherwise (single-track recordings).
pub fn format_segment_line(s: &TranscriptSegment) -> String {
    let mins = s.start_ms / 60_000;
    let secs = (s.start_ms % 60_000) / 1000;
    match s.speaker {
        Some(sp) => format!("[{:02}:{:02}] **{}:** {}\n", mins, secs, sp.label(), s.text),
        None => format!("[{:02}:{:02}] {}\n", mins, secs, s.text),
    }
}

fn format_tags_yaml(tags: &[String]) -> String {
    let mut all: Vec<&str> = tags.iter().map(|s| s.as_str()).collect();
    if !all.contains(&"meeting") {
        all.insert(0, "meeting");
    }
    if !all.contains(&"ai-draft") {
        // Mark drafts so the user knows they're auto-generated.
        let pos = all.iter().position(|t| *t == "meeting").map(|i| i + 1).unwrap_or(0);
        all.insert(pos, "ai-draft");
    }
    format!("[{}]", all.join(", "))
}

/// YAML double-quoted scalar: safe for titles with `:`, `#`, quotes, etc.
pub fn yaml_quote(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    format!("\"{}\"", cleaned.replace('\\', "\\\\").replace('"', "\\\""))
}

fn format_list_yaml(items: &[String]) -> String {
    if items.is_empty() {
        "[]".to_string()
    } else {
        format!("[{}]", items.join(", "))
    }
}

pub fn day_name_es(dt: &DateTime<Local>) -> &'static str {
    match dt.weekday() {
        chrono::Weekday::Mon => "lunes",
        chrono::Weekday::Tue => "martes",
        chrono::Weekday::Wed => "miércoles",
        chrono::Weekday::Thu => "jueves",
        chrono::Weekday::Fri => "viernes",
        chrono::Weekday::Sat => "sábado",
        chrono::Weekday::Sun => "domingo",
    }
}

pub fn slugify(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_dash = true;
    for ch in s.chars() {
        let normalized = match ch {
            'á' | 'à' | 'ä' | 'â' | 'Á' | 'À' | 'Ä' | 'Â' => 'a',
            'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'Ó' | 'Ò' | 'Ö' | 'Ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'u',
            'ñ' | 'Ñ' => 'n',
            c => c,
        };
        if normalized.is_ascii_alphanumeric() {
            out.push(normalized.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

// Keep backward-compat with phase-3 transcribe-wav binary.
pub fn write_basic_md(
    output_dir: &Path,
    title: &str,
    started_at: DateTime<Local>,
    segments: &[TranscriptSegment],
    audio_path: &Path,
) -> Result<PathBuf> {
    fs::create_dir_all(output_dir)?;
    let slug = slugify(title);
    let filename = format!(
        "{}-{}.md",
        started_at.format("%Y-%m-%d-%H%M"),
        slug
    );
    let path = output_dir.join(&filename);

    let audio_filename = audio_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let mut body = String::new();
    body.push_str("---\n");
    body.push_str(&format!("date: {}\n", started_at.format("%Y-%m-%d")));
    body.push_str(&format!("time: {}\n", started_at.format("%H:%M")));
    body.push_str(&format!("title: {}\n", yaml_quote(title)));
    body.push_str(&format!("audio: {audio_filename}\n"));
    body.push_str("tags: [meeting, ai-draft]\n");
    body.push_str("source: stt-md\n");
    body.push_str("---\n\n");
    body.push_str(&format!("# {title}\n\n"));
    body.push_str("## Transcripción\n\n");
    for s in segments {
        body.push_str(&format_segment_line(s));
    }

    fs::write(&path, body)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_strips_accents_and_symbols() {
        assert_eq!(slugify("Acme: standup #2 (María)"), "acme-standup-2-maria");
        assert_eq!(slugify("  ---  "), "");
        assert_eq!(slugify("año nuevo"), "ano-nuevo");
    }

    #[test]
    fn yaml_quote_escapes_specials() {
        assert_eq!(yaml_quote("plain"), "\"plain\"");
        assert_eq!(yaml_quote("Sync: roadmap"), "\"Sync: roadmap\"");
        assert_eq!(yaml_quote("con \"comillas\""), "\"con \\\"comillas\\\"\"");
        assert_eq!(yaml_quote("back\\slash"), "\"back\\\\slash\"");
        assert_eq!(yaml_quote("multi\nline"), "\"multi line\"");
    }

    #[test]
    fn format_segment_line_renders_speaker_label() {
        use crate::transcription::Speaker;
        let mut s = TranscriptSegment {
            start_ms: 65_000,
            end_ms: 66_000,
            text: "hola".to_string(),
            speaker: Some(Speaker::Me),
        };
        assert_eq!(format_segment_line(&s), "[01:05] **yo:** hola\n");
        s.speaker = Some(Speaker::Them);
        assert_eq!(format_segment_line(&s), "[01:05] **ellos:** hola\n");
        s.speaker = None;
        assert_eq!(format_segment_line(&s), "[01:05] hola\n");
    }

    #[test]
    fn format_tags_adds_meeting_and_ai_draft_once() {
        assert_eq!(
            format_tags_yaml(&["acme".to_string()]),
            "[meeting, ai-draft, acme]"
        );
        assert_eq!(
            format_tags_yaml(&["meeting".to_string(), "ai-draft".to_string()]),
            "[meeting, ai-draft]"
        );
        assert_eq!(format_tags_yaml(&[]), "[meeting, ai-draft]");
    }
}
