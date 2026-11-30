use anyhow::{Context, Result};
use std::path::Path;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use super::TranscriptSegment;

const DEFAULT_INITIAL_PROMPT: &str =
    "Reunión técnica de software en español. Vocabulario común: \
     whisper, Ollama, Obsidian, vault, prompt, LLM, frontend, backend, \
     deploy, sprint, standup, PR, merge, commit.";

pub struct WhisperEngine {
    ctx: WhisperContext,
}

impl WhisperEngine {
    pub fn load(model_path: &Path) -> Result<Self> {
        // whisper.cpp and ggml print some seventy lines of model and Metal
        // details per load; with nothing listening on the hooks they go
        // nowhere, and the log keeps to what the app itself has to say.
        whisper_rs::install_logging_hooks();
        let model_str = model_path
            .to_str()
            .context("model path is not valid UTF-8")?;
        let params = WhisperContextParameters::default();
        let ctx = WhisperContext::new_with_params(model_str, params)
            .with_context(|| format!("failed to load whisper model at {model_str}"))?;
        Ok(Self { ctx })
    }

    /// Transcribe 16kHz mono f32 samples. `language` is a whisper.cpp language
    /// code ("es", "en", "auto", …). `initial_prompt` biases spelling of domain
    /// vocabulary; `None` uses a generic Spanish default.
    ///
    /// Long recordings are cut at quiet points into windows of at most
    /// ~30 s and each window is decoded independently. Feeding whisper.cpp a
    /// full 90-minute buffer lets one bad decode (e.g. echoing the prompt)
    /// poison every later window through the carried-over context, and the
    /// rest of the meeting silently vanishes. Silent windows are skipped,
    /// which is also where whisper invents text.
    pub fn transcribe(
        &self,
        samples_16k_mono: &[f32],
        language: &str,
        initial_prompt: Option<&str>,
    ) -> Result<Vec<TranscriptSegment>> {
        self.transcribe_with_progress(samples_16k_mono, language, initial_prompt, &mut |_, _| {})
    }

    /// Like [`Self::transcribe`], calling `on_window(done, total)` after each
    /// window is decoded so a long meeting can show how far along it is.
    pub fn transcribe_with_progress(
        &self,
        samples_16k_mono: &[f32],
        language: &str,
        initial_prompt: Option<&str>,
        on_window: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<TranscriptSegment>> {
        self.decode(samples_16k_mono, speech_windows(samples_16k_mono), language, initial_prompt, on_window)
    }

    /// A dictation: the same decode, for audio that may be one short phrase.
    ///
    /// A meeting window with under a second of voice is a cough or a chair
    /// and is skipped, and the quiet at its edges is trimmed against the
    /// recording's own noise floor. A dictation is someone who pressed a key
    /// to talk: "sí, dale" has to come out, and in ten seconds of nothing but
    /// speech that floor is speech too, so trimming by it would eat soft
    /// syllables. Anything with a little voice in it is decoded whole.
    pub fn transcribe_dictation(
        &self,
        samples_16k_mono: &[f32],
        language: &str,
        initial_prompt: Option<&str>,
    ) -> Result<String> {
        let windows = if samples_16k_mono.len() > MAX_WINDOW {
            speech_windows(samples_16k_mono)
        } else {
            let voiced = frame_rms(samples_16k_mono).iter().filter(|r| **r > SILENCE_FLOOR_RMS).count();
            match voiced >= MIN_VOICED_FRAMES_DICTATION {
                true => vec![(0, samples_16k_mono.len())],
                false => Vec::new(),
            }
        };
        let segments = self.decode(samples_16k_mono, windows, language, initial_prompt, &mut |_, _| {})?;
        Ok(segments.iter().map(|s| s.text.trim()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" "))
    }

    fn decode(
        &self,
        samples_16k_mono: &[f32],
        windows: Vec<(usize, usize)>,
        language: &str,
        initial_prompt: Option<&str>,
        on_window: &mut dyn FnMut(usize, usize),
    ) -> Result<Vec<TranscriptSegment>> {
        let prompt = initial_prompt.unwrap_or(DEFAULT_INITIAL_PROMPT);
        let mut state = self.ctx.create_state()?;
        let mut segments = Vec::new();
        let mut dropped = 0usize;

        let total = windows.len();
        for (done, (start, end)) in windows.into_iter().enumerate() {
            let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            params.set_language(Some(language));
            params.set_translate(false);
            params.set_no_context(true);
            params.set_print_special(false);
            params.set_print_progress(false);
            params.set_print_realtime(false);
            params.set_print_timestamps(false);
            params.set_n_threads(num_cpus_for_whisper());
            params.set_initial_prompt(prompt);

            // whisper.cpp refuses less than a second of audio outright.
            let window = &samples_16k_mono[start..end];
            if window.len() < MIN_DECODE_SAMPLES {
                let mut padded = window.to_vec();
                padded.resize(MIN_DECODE_SAMPLES, 0.0);
                state.full(params, &padded)?;
            } else {
                state.full(params, window)?;
            }

            let offset_ms = (start as i64 * 1000) / SAMPLE_RATE as i64;
            for i in 0..state.full_n_segments() {
                let Some(seg) = state.get_segment(i) else {
                    continue;
                };
                let raw = seg.to_str_lossy()?;
                let Some(text) = strip_prompt_leak(raw.trim(), prompt) else {
                    continue;
                };
                let text = strip_speaker_label(&text).to_string();
                if is_known_hallucination(&text) || is_foreign_script(&text, language) {
                    dropped += 1;
                    continue;
                }
                segments.push(TranscriptSegment {
                    start_ms: offset_ms + seg.start_timestamp() * 10,
                    end_ms: offset_ms + seg.end_timestamp() * 10,
                    text,
                    speaker: None,
                });
            }
            on_window(done + 1, total);
        }

        if dropped > 0 {
            println!("[stt-md] dropped {dropped} hallucinated segments (credits, sound captions, foreign script)");
        }
        drop_repetition_runs(&mut segments);
        Ok(segments)
    }
}

/// How many windows [`WhisperEngine::transcribe`] will decode for this audio:
/// the unit its progress is counted in.
pub fn speech_window_count(samples_16k_mono: &[f32]) -> usize {
    speech_windows(samples_16k_mono).len()
}

const SAMPLE_RATE: usize = 16_000;
const FRAME: usize = SAMPLE_RATE / 50; // 20 ms
const MAX_WINDOW: usize = 28 * SAMPLE_RATE;
const MIN_WINDOW: usize = 18 * SAMPLE_RATE;
/// Absolute floor below which a frame is silence regardless of the recording's
/// noise level (~-45 dBFS). Room noise after a meeting sits around -50 dBFS
/// and is exactly what whisper turns into "Gracias por ver el video".
const SILENCE_FLOOR_RMS: f32 = 0.0056;
/// Voiced frames a window needs to be worth decoding (1 s): a cough, a door
/// or a chair isn't speech.
const MIN_VOICED_FRAMES: usize = 50;
/// The same for a dictation (0.2 s): one word is a dictation.
const MIN_VOICED_FRAMES_DICTATION: usize = 10;
/// The shortest buffer whisper.cpp decodes, with some margin (1.1 s).
const MIN_DECODE_SAMPLES: usize = SAMPLE_RATE + SAMPLE_RATE / 10;
/// Quiet kept on each side of a window's speech (0.5 s), so a soft first or
/// last syllable below the threshold is not cut off.
const EDGE_PAD_FRAMES: usize = 25;

fn frame_rms(samples: &[f32]) -> Vec<f32> {
    samples
        .chunks(FRAME)
        .map(|f| (f.iter().map(|x| x * x).sum::<f32>() / f.len() as f32).sqrt())
        .collect()
}

/// Splits the buffer into windows no longer than `MAX_WINDOW`, cutting at the
/// quietest frame between `MIN_WINDOW` and `MAX_WINDOW` so words aren't split,
/// and drops windows with no frame above the speech threshold.
fn speech_windows(samples: &[f32]) -> Vec<(usize, usize)> {
    let rms = frame_rms(samples);
    if rms.is_empty() {
        return Vec::new();
    }
    let mut sorted = rms.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let noise_floor = sorted[sorted.len() / 10];
    let threshold = (noise_floor * 4.0).max(SILENCE_FLOOR_RMS);

    let max_frames = MAX_WINDOW / FRAME;
    let min_frames = MIN_WINDOW / FRAME;
    let mut windows = Vec::new();
    let mut start = 0;
    while start < rms.len() {
        let end = if rms.len() - start <= max_frames {
            rms.len()
        } else {
            let lo = start + min_frames;
            let hi = start + max_frames;
            (lo..hi)
                .min_by(|&a, &b| rms[a].total_cmp(&rms[b]))
                .map_or(hi, |i| i + 1)
        };
        let is_voiced = |r: &f32| *r > threshold;
        let voiced = rms[start..end].iter().filter(|r| is_voiced(r)).count();
        if voiced >= MIN_VOICED_FRAMES {
            // Hand whisper the speech, not the silence around it. A window
            // that opens with ten quiet seconds comes back with its first
            // segment stamped at the start of the window, which put the
            // other side's answer at the same second as the question and
            // shuffled who said what when the two tracks were merged.
            let first = start + rms[start..end].iter().position(is_voiced).unwrap_or(0);
            let last = start + rms[start..end].iter().rposition(is_voiced).unwrap_or(end - start - 1);
            let from = first.saturating_sub(EDGE_PAD_FRAMES).max(start);
            let to = (last + 1 + EDGE_PAD_FRAMES).min(end);
            windows.push((from * FRAME, (to * FRAME).min(samples.len())));
        }
        start = end;
    }
    windows
}

/// Phrases whisper produces from noise or silence, learned from subtitle
/// credits in its training data. Matched against the whole segment only, so
/// a real "gracias" inside a sentence survives.
fn is_known_hallucination(text: &str) -> bool {
    const PHRASES: &[&str] = &[
        "gracias por ver el video",
        "gracias por ver",
        "suscríbete al canal",
        "suscríbete",
        "subtítulos realizados por la comunidad de amara.org",
        "subtítulos por la comunidad de amara.org",
        "thanks for watching",
        "thank you for watching",
    ];
    let t = text
        .trim()
        .trim_matches(|c: char| c.is_ascii_punctuation() || c == '¡' || c == '¿')
        .to_lowercase();
    // Sound-effect captions: "*sad music*", "[Música]", "(risas)".
    let bracketed = [('*', '*'), ('[', ']'), ('(', ')')]
        .iter()
        .any(|&(o, c)| text.trim().starts_with(o) && text.trim().ends_with(c));
    bracketed || PHRASES.contains(&t.as_str())
}

/// Text in a script the meeting's language doesn't use. Over noise whisper
/// drifts into other languages mid-segment ("…y Islands la рубemma del
/// barco…", "*헤a*"), and no Spanish or English meeting has Cyrillic, Hangul,
/// CJK or Arabic in it. Off when the language is "auto".
fn is_foreign_script(text: &str, language: &str) -> bool {
    // Bytes that were not UTF-8 at all: the decode fell apart mid-token
    // and left a replacement character behind, whatever the language.
    if text.contains('\u{FFFD}') {
        return true;
    }
    if !matches!(language, "es" | "en" | "pt") {
        return false;
    }
    text.chars().any(|c| {
        matches!(c as u32,
            0x0400..=0x04FF | 0x0600..=0x06FF | 0x1100..=0x11FF | 0x3040..=0x30FF
            | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF
            // Vietnamese tone marks: "Una autos puedaảo".
            | 0x1EA0..=0x1EF9)
            // Latin letters these languages don't have. Over the faint echo
            // of a call the mic track comes back as Icelandic or Turkish
            // ("Já, við erum tvekta megið enklare", "Skasında").
            || matches!(c, 'ð' | 'Ð' | 'þ' | 'Þ' | 'ı' | 'ğ' | 'ş' | 'ő' | 'ű' | 'ł')
    })
}

/// How much of `phrase` is echoed at the start of `text`, in bytes.
///
/// An exact prefix match misses the leak often enough to matter: a 31-minute
/// meeting came back with "Vocabulario comú, dígame, dígame" scattered through
/// it because the prompt says "común" and the decode ate the n, so the strip
/// below never fired. Accept a prefix that covers nearly all of the phrase and
/// let it end mid-word; twelve literal characters of overlap with the prompt
/// is already far more than ordinary Spanish produces by accident.
fn leaked_prefix_len(text: &str, phrase: &str) -> Option<usize> {
    let mut text_chars = text.char_indices();
    let mut phrase_chars = phrase.chars();
    let mut matched_bytes = 0;
    let mut matched_chars = 0;
    while let (Some((i, t)), Some(p)) = (text_chars.next(), phrase_chars.next()) {
        if !t.to_lowercase().eq(p.to_lowercase()) {
            break;
        }
        matched_bytes = i + t.len_utf8();
        matched_chars += 1;
    }
    let phrase_len = phrase.chars().count();
    (matched_chars >= 12 && matched_chars * 10 >= phrase_len * 9).then_some(matched_bytes)
}

/// Whether what survived a prompt leak is worth keeping.
///
/// Only ever asked about the tail of a decode that already echoed the prompt,
/// so the bar is high: by then the window has gone off the rails, and a couple
/// of words of filler ("dígame, dígame") say less than they cost to read. Real
/// speech that happens to repeat itself never reaches here.
fn is_leak_residue(text: &str) -> bool {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.len() < 3 || words.windows(2).all(|w| w[0] == w[1])
}

/// whisper.cpp sometimes echoes the initial prompt back as if it had been
/// spoken ("Vocabulario común: …"). Strips a leading prompt phrase from the
/// segment and drops segments that are nothing but prompt text.
fn strip_prompt_leak(text: &str, prompt: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let prompt_lower = prompt.to_lowercase();
    if lower.len() >= 8 && prompt_lower.contains(lower.trim_end_matches(['.', ','])) {
        return None;
    }
    // The prompt recited over and over inside one segment is a decode stuck
    // in a loop: "The offer examinates. Vocabulario común: The offer
    // examinates. Vocabulario común: …". Nothing in it was said.
    let recited = prompt_lower
        .split(['.', ':'])
        .map(str::trim)
        .filter(|p| p.len() >= 12)
        .any(|phrase| lower.matches(phrase).count() >= 2);
    if recited {
        return None;
    }
    let mut rest = text;
    for phrase in prompt.split(['.', ':']).map(str::trim).filter(|p| p.len() >= 8) {
        if let Some(len) = leaked_prefix_len(rest, phrase).or_else(|| leaked_label_len(rest, phrase)) {
            rest = rest[len..].trim_start_matches([':', '.', ',', ' ']);
        }
    }
    let leaked = rest.len() != text.len();
    let rest = rest.trim();
    if rest.is_empty() || (leaked && (is_leak_residue(rest) || is_quoted(rest))) {
        return None;
    }
    Some(rest.to_string())
}

/// A leak cut down to the phrase's first word used as a label: the prompt
/// says "Vocabulario común: …" and the decode opens with "Vocabulario: …".
/// Too short for [`leaked_prefix_len`], but nobody starts a sentence that way.
fn leaked_label_len(text: &str, phrase: &str) -> Option<usize> {
    let label = phrase.split_whitespace().next().filter(|w| w.chars().count() >= 8)?;
    let head = text.get(..label.len())?;
    (head.to_lowercase() == label.to_lowercase() && text[label.len()..].starts_with(':'))
        .then_some(label.len())
}

/// Text that is one quotation from start to end. After a prompt leak that is
/// how whisper writes speech it could not make out: three in one meeting,
/// every one invented ("Solid, vién, dos, soli, kiela pecsí, siénti").
fn is_quoted(text: &str) -> bool {
    let inner = text.trim_end_matches(['.', ',', '…', ' ']);
    inner.len() >= 2 && inner.starts_with('"') && inner.ends_with('"')
}

/// Drops the subtitle-style speaker label whisper.cpp invents from the audio
/// ("Luis García: te cacho, es interesante"). The name rides into the note's
/// `people`, which is how a meeting between two people came back listing three
/// strangers. Both tracks already know who is talking, so a label is noise.
fn strip_speaker_label(text: &str) -> &str {
    let Some((head, tail)) = text.split_once(": ") else {
        return text;
    };
    let words: Vec<&str> = head.split_whitespace().collect();
    let looks_like_name = (2..=3).contains(&words.len())
        && head.len() <= 32
        && words.iter().all(|w| {
            let mut chars = w.chars();
            chars.next().is_some_and(char::is_uppercase) && chars.all(|c| !c.is_uppercase())
        });
    if looks_like_name {
        tail.trim_start()
    } else {
        text
    }
}

fn num_cpus_for_whisper() -> std::os::raw::c_int {
    // Leave one core for the UI / OS.
    let physical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (physical.saturating_sub(1).max(1)) as _
}

/// whisper.cpp can get stuck repeating the same phrase verbatim over
/// silence or noise. Removes every run of identical consecutive segments long
/// enough to be a hallucination loop, keeping what comes after it: with
/// windowed decoding a loop in one stretch says nothing about the rest of the
/// meeting.
///
/// The threshold is deliberately high: real conversation legitimately
/// repeats short interjections ("No. No. No. No.", "¿Puedo? ¿Puedo?
/// ¿Puedo? ¿Puedo?") up to ~10 times in a row, while observed whisper.cpp
/// hallucination loops run 15-140+ times once they start.
fn drop_repetition_runs(segments: &mut Vec<TranscriptSegment>) {
    const RUN_THRESHOLD: usize = 20;
    let normalized: Vec<String> = segments
        .iter()
        .map(|s| s.text.trim().to_lowercase())
        .collect();
    let mut keep = vec![true; segments.len()];
    let mut run_start = 0;
    for i in 1..=normalized.len() {
        if i < normalized.len() && normalized[i] == normalized[i - 1] {
            continue;
        }
        if i - run_start >= RUN_THRESHOLD {
            keep[run_start..i].fill(false);
        }
        run_start = i;
    }
    let mut keep = keep.into_iter();
    segments.retain(|_| keep.next().unwrap_or(true));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(text: &str) -> TranscriptSegment {
        TranscriptSegment {
            start_ms: 0,
            end_ms: 0,
            text: text.to_string(),
            speaker: None,
        }
    }

    fn texts(segments: &[TranscriptSegment]) -> Vec<&str> {
        segments.iter().map(|s| s.text.as_str()).collect()
    }

    const PROMPT: &str = "Reunión técnica de software en español chileno. \
        Vocabulario común: whisper, Ollama, Obsidian, vault, prompt, LLM.";

    #[test]
    fn strips_prompt_leak_even_when_whisper_drops_a_letter() {
        // The decode that cost half a meeting: "común" came back as "comú".
        assert_eq!(strip_prompt_leak("Vocabulario comú: sí, con el hijo", PROMPT), Some("sí, con el hijo".to_string()));
    }

    #[test]
    fn drops_a_leak_that_leaves_nothing_but_filler() {
        for junk in [
            "Vocabulario comú, dígame, dígame, dígame.",
            "Vocabulario comú, dígame, dígame.",
            "Vocabulario comú, dígame.",
        ] {
            assert_eq!(strip_prompt_leak(junk, PROMPT), None, "{junk}");
        }
    }

    #[test]
    fn drops_a_segment_that_recites_the_prompt_in_a_loop() {
        let looped = "The offer examinates. Vocabulario común: The offer examinates. Vocabulario común: The offer examinates.";
        assert_eq!(strip_prompt_leak(looped, PROMPT), None);
        // Saying the phrase once, mid-sentence, is still speech.
        let once = "Armemos un vocabulario común para el equipo";
        assert_eq!(strip_prompt_leak(once, PROMPT).as_deref(), Some(once));
    }

    #[test]
    fn drops_a_leak_followed_by_a_quotation_nobody_said() {
        for junk in [
            "Vocabulario común: \"Solid, vién, dos, soli, kiela pecsí, siénti\".",
            "Vocabulario: \"Ya, vamos erum tvekta megid enklare.\"",
        ] {
            assert_eq!(strip_prompt_leak(junk, PROMPT), None, "{junk}");
        }
        // Real speech after the same leak survives, minus the label.
        assert_eq!(
            strip_prompt_leak("Vocabulario: y no pueden jugar, solo mostrarle el escenario", PROMPT).as_deref(),
            Some("y no pueden jugar, solo mostrarle el escenario")
        );
        // A quotation with no leak in front is somebody quoting.
        let quoting = "\"No me alcanza\", dijo el cliente.";
        assert_eq!(strip_prompt_leak(quoting, PROMPT).as_deref(), Some(quoting));
        let all_quote = "\"No me alcanza.\"";
        assert_eq!(strip_prompt_leak(all_quote, PROMPT).as_deref(), Some(all_quote));
    }

    #[test]
    fn keeps_speech_that_merely_shares_a_word_with_the_prompt() {
        let text = "Vocabulario aparte, el agente tiene que validar la receta";
        assert_eq!(strip_prompt_leak(text, PROMPT), Some(text.to_string()));
        assert_eq!(strip_prompt_leak("prompt de entrada", PROMPT), Some("prompt de entrada".to_string()));
    }

    #[test]
    fn strips_invented_speaker_labels() {
        assert_eq!(strip_speaker_label("Luis García: te cacho, es interesante"), "te cacho, es interesante");
        assert_eq!(strip_speaker_label("José Ballestero: ya"), "ya");
    }

    #[test]
    fn keeps_a_colon_that_is_not_a_speaker_label() {
        let quoted = "Le decimos: mira, ocupa esta plataforma";
        assert_eq!(strip_speaker_label(quoted), quoted);
        let listing = "Tenemos tres canales: WhatsApp, Instagram y TikTok";
        assert_eq!(strip_speaker_label(listing), listing);
    }

    #[test]
    fn drop_repetition_runs_keeps_speech_after_loop() {
        let mut segments = vec![seg("hola"), seg("como estas")];
        segments.extend((0..20).map(|_| seg("Eu sei que ainda não terminam.")));
        segments.push(seg("seguimos"));
        drop_repetition_runs(&mut segments);
        assert_eq!(texts(&segments), vec!["hola", "como estas", "seguimos"]);
    }

    #[test]
    fn drop_repetition_runs_is_case_insensitive() {
        let mut segments = vec![seg("hola")];
        for i in 0..20 {
            segments.push(seg(if i % 2 == 0 {
                "Eu sei que ainda não terminam."
            } else {
                "EU SEI QUE AINDA NÃO TERMINAM."
            }));
        }
        drop_repetition_runs(&mut segments);
        assert_eq!(texts(&segments), vec!["hola"]);
    }

    #[test]
    fn drop_repetition_runs_ignores_short_runs() {
        // Real dialogue legitimately repeats short interjections many times
        // in a row ("No. No. No. No.", "¿Puedo? ¿Puedo? ¿Puedo? ¿Puedo?").
        // Observed max in real transcripts: 11 in a row.
        let mut segments = vec![seg("antes")];
        segments.extend((0..11).map(|_| seg("¿Puedo?")));
        segments.push(seg("despues"));
        drop_repetition_runs(&mut segments);
        assert_eq!(segments.len(), 13);
    }

    #[test]
    fn known_hallucinations_are_whole_segment_matches() {
        assert!(is_known_hallucination("Gracias por ver el video."));
        assert!(is_known_hallucination("¡Suscríbete al canal!"));
        assert!(is_known_hallucination("*sad music*"));
        assert!(is_known_hallucination("[Música]"));
        assert!(!is_known_hallucination("Gracias."));
        assert!(!is_known_hallucination("Gracias por ver el video que mandaste ayer."));
        assert!(!is_known_hallucination("Sí, (bueno) eso."));
    }

    #[test]
    fn strip_prompt_leak_removes_leading_prompt_phrase() {
        let prompt = "Reunión técnica en español. Vocabulario común: Ollama, vault.";
        assert_eq!(
            strip_prompt_leak("Vocabulario común: Te mando el archivo después.", prompt).as_deref(),
            Some("Te mando el archivo después.")
        );
        assert_eq!(strip_prompt_leak("Vocabulario común:", prompt), None);
        assert_eq!(strip_prompt_leak("Ollama, vault.", prompt), None);
        assert_eq!(strip_prompt_leak("Sí.", prompt).as_deref(), Some("Sí."));
        assert_eq!(
            strip_prompt_leak("Hablemos del vault", prompt).as_deref(),
            Some("Hablemos del vault")
        );
    }

    fn tone(secs: f32) -> Vec<f32> {
        (0..(secs * SAMPLE_RATE as f32) as usize)
            .map(|i| 0.2 * (i as f32 * 0.05).sin())
            .collect()
    }

    #[test]
    fn speech_windows_skip_silence_and_cap_length() {
        let mut audio = tone(40.0);
        audio.extend(vec![0.0; 60 * SAMPLE_RATE]);
        audio.extend(tone(10.0));
        let windows = speech_windows(&audio);
        assert!(windows.iter().all(|(s, e)| e - s <= MAX_WINDOW));
        let covered: usize = windows.iter().map(|(s, e)| e - s).sum();
        assert!(covered < 80 * SAMPLE_RATE, "silence was not skipped: {covered}");
        assert_eq!(windows.last().unwrap().1, audio.len());
        assert_eq!(windows[0].0, 0);
    }

    #[test]
    fn speech_windows_start_where_the_speech_does() {
        // Ten quiet seconds, five of speech, ten quiet: the other side
        // waiting for their turn, as the system track sees it.
        let mut audio = vec![0.0; 10 * SAMPLE_RATE];
        audio.extend(tone(5.0));
        audio.extend(vec![0.0; 10 * SAMPLE_RATE]);
        let windows = speech_windows(&audio);
        assert_eq!(windows.len(), 1);
        let (start, end) = windows[0];
        let secs = |samples: usize| samples as f32 / SAMPLE_RATE as f32;
        assert!((secs(start) - 9.5).abs() < 0.05, "starts at {}", secs(start));
        assert!((secs(end) - 15.5).abs() < 0.05, "ends at {}", secs(end));
    }

    #[test]
    fn speech_windows_empty_for_silence() {
        assert!(speech_windows(&vec![0.0; 120 * SAMPLE_RATE]).is_empty());
        assert!(speech_windows(&[]).is_empty());
    }

    #[test]
    fn foreign_script_only_trips_on_scripts_spanish_never_uses() {
        assert!(is_foreign_script("y Islands la рубemma del barco", "es"));
        assert!(is_foreign_script("*헤a*", "es"));
        assert!(!is_foreign_script("Ñandú, pingüino, acción: ¿sí?", "es"));
        assert!(!is_foreign_script("Søren y François van a São Paulo", "es"));
        // The mic track over the echo of a call, as it really came back.
        assert!(is_foreign_script("Já, við erum tvekta megið enklare.", "es"));
        assert!(is_foreign_script("Una autos puedaảo.", "es"));
        assert!(is_foreign_script("en segundo Skasında.", "es"));
        // Broken bytes are garbage in any language.
        assert!(is_foreign_script("Cla\u{FFFD}energy", "auto"));
        assert!(!is_foreign_script("рубемма", "auto"));
    }

    #[test]
    fn drop_repetition_runs_noop_when_all_distinct() {
        let mut segments = vec![seg("a"), seg("b"), seg("c")];
        drop_repetition_runs(&mut segments);
        assert_eq!(texts(&segments), vec!["a", "b", "c"]);
    }
}
