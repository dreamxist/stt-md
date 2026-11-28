//! Puts the meeting's sound into its screen recording.
//!
//! The screen is recorded without audio (see `screen_video`), so once the
//! meeting is over its mic and system tracks are mixed, encoded to AAC with
//! `afconvert` and added to the mp4 by AVFoundation. The export is a
//! passthrough: the HEVC video is copied as it is, never re-encoded.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use block2::RcBlock;
use crossbeam_channel::bounded;
use objc2::AnyThread;
use objc2_av_foundation::{
    AVAsset, AVAssetExportPresetPassthrough, AVAssetExportSession, AVAssetExportSessionStatus,
    AVFileTypeMPEG4, AVMediaTypeAudio, AVMediaTypeVideo, AVMutableComposition, AVURLAsset,
};
use objc2_core_media::{kCMTimeZero, CMTimeRange};
use objc2_foundation::{NSString, NSURL};

/// Speech at 16 kHz mono needs little: 32 kbps AAC is about 0.24 MB a minute.
const AAC_BITRATE: &str = "32000";

/// Copying an hour of HEVC into a new container takes seconds; this only
/// guards against an export that never calls back.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(600);

/// Mixes the mic and system tracks (16 kHz mono) for listening. Summed, not
/// averaged: the two sides rarely speak at once, and halving both would make
/// the whole meeting quieter to fix the moments they overlap. Those are
/// clipped instead. `skip` drops the audio recorded before the video started.
pub fn mix_tracks(mic: &[f32], sys: Option<&[f32]>, skip: usize) -> Vec<f32> {
    let sys = sys.unwrap_or(&[]);
    let len = mic.len().max(sys.len());
    (skip..len)
        .map(|i| {
            let m = mic.get(i).copied().unwrap_or(0.0);
            let s = sys.get(i).copied().unwrap_or(0.0);
            (m + s).clamp(-1.0, 1.0)
        })
        .collect()
}

/// Whether the file already has a sound track: a retried job must not add a
/// second one.
pub fn has_audio(video: &Path) -> bool {
    let url = file_url(video);
    let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
    let Some(audio) = (unsafe { AVMediaTypeAudio }) else {
        return false;
    };
    #[allow(deprecated)]
    let tracks = unsafe { asset.tracksWithMediaType(audio) };
    tracks.count() > 0
}

/// Adds `samples` (16 kHz mono) to `video` as an AAC track, in place.
pub fn add_audio(video: &Path, samples: &[f32], sample_rate: u32) -> Result<()> {
    let base = video.with_extension("");
    let wav = base.with_extension("mix.wav");
    let m4a = base.with_extension("mix.m4a");
    let out = base.with_extension("muxing.mp4");
    let result = write_wav(&wav, samples, sample_rate)
        .and_then(|()| encode_aac(&wav, &m4a))
        .and_then(|()| mux(video, &m4a, &out))
        .and_then(|()| {
            std::fs::rename(&out, video)
                .with_context(|| format!("no se pudo reemplazar {}", video.display()))
        });
    for leftover in [&wav, &m4a, &out] {
        let _ = std::fs::remove_file(leftover);
    }
    result
}

fn write_wav(path: &Path, samples: &[f32], sample_rate: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec)?;
    for s in samples {
        writer.write_sample((s * i16::MAX as f32) as i16)?;
    }
    writer.finalize()?;
    Ok(())
}

fn encode_aac(wav: &Path, m4a: &Path) -> Result<()> {
    let output = Command::new("/usr/bin/afconvert")
        .args(["-f", "m4af", "-d", "aac", "-b", AAC_BITRATE])
        .arg(wav)
        .arg(m4a)
        .output()
        .context("no se pudo ejecutar afconvert")?;
    if !output.status.success() {
        bail!(
            "afconvert falló: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

fn file_url(path: &Path) -> objc2::rc::Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

/// Video from `video`, sound from `audio`, written to `out` without
/// re-encoding either. The sound is cut to the video's length.
fn mux(video: &Path, audio: &Path, out: &Path) -> Result<()> {
    let (Some(video_type), Some(audio_type), Some(mp4)) =
        (unsafe { AVMediaTypeVideo }, unsafe { AVMediaTypeAudio }, unsafe { AVFileTypeMPEG4 })
    else {
        bail!("AVFoundation no expone los tipos de medio");
    };
    let video_asset = unsafe { AVURLAsset::URLAssetWithURL_options(&file_url(video), None) };
    let audio_asset = unsafe { AVURLAsset::URLAssetWithURL_options(&file_url(audio), None) };

    #[allow(deprecated)]
    let (video_track, audio_track) = unsafe {
        (
            video_asset.tracksWithMediaType(video_type).firstObject(),
            audio_asset.tracksWithMediaType(audio_type).firstObject(),
        )
    };
    let video_track = video_track.context("el video no tiene pista de imagen")?;
    let audio_track = audio_track.context("el audio codificado no tiene pista")?;

    let composition = unsafe { AVMutableComposition::composition() };
    unsafe {
        let duration = video_asset.duration();
        let zero = kCMTimeZero;
        let target_video = composition
            .addMutableTrackWithMediaType_preferredTrackID(video_type, 0)
            .context("no se pudo crear la pista de video")?;
        target_video
            .insertTimeRange_ofTrack_atTime_error(
                CMTimeRange::new(zero, duration),
                &video_track,
                zero,
            )
            .map_err(|e| anyhow!("no se pudo copiar la imagen: {}", e.localizedDescription()))?;
        let target_audio = composition
            .addMutableTrackWithMediaType_preferredTrackID(audio_type, 0)
            .context("no se pudo crear la pista de audio")?;
        target_audio
            .insertTimeRange_ofTrack_atTime_error(
                CMTimeRange::new(zero, duration.minimum(audio_asset.duration())),
                &audio_track,
                zero,
            )
            .map_err(|e| anyhow!("no se pudo copiar el audio: {}", e.localizedDescription()))?;
    }

    let asset: &AVAsset = &composition;
    let session = unsafe {
        AVAssetExportSession::initWithAsset_presetName(
            AVAssetExportSession::alloc(),
            asset,
            AVAssetExportPresetPassthrough,
        )
    }
    .context("AVFoundation no acepta exportar esta composición")?;
    unsafe {
        session.setOutputURL(Some(&file_url(out)));
        session.setOutputFileType(Some(mp4));
    }

    let (done_tx, done_rx) = bounded::<()>(1);
    let handler = RcBlock::new(move || {
        let _ = done_tx.try_send(());
    });
    unsafe { session.exportAsynchronouslyWithCompletionHandler(&handler) };
    done_rx
        .recv_timeout(EXPORT_TIMEOUT)
        .map_err(|_| anyhow!("la exportación del video no terminó"))?;

    match unsafe { session.status() } {
        AVAssetExportSessionStatus::Completed => Ok(()),
        status => {
            let reason = unsafe { session.error() }
                .map(|e| e.localizedDescription().to_string())
                .unwrap_or_else(|| format!("estado {}", status.0));
            Err(anyhow!("no se pudo exportar el video con audio: {reason}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mix_keeps_both_sides_and_clips_where_they_overlap() {
        let mic = [0.5, 0.5, 0.9];
        let sys = [0.25, -0.5, 0.9, 0.1];
        assert_eq!(mix_tracks(&mic, Some(&sys), 0), vec![0.75, 0.0, 1.0, 0.1]);
    }

    #[test]
    fn audio_from_before_the_video_started_is_dropped() {
        assert_eq!(mix_tracks(&[0.1, 0.2, 0.3], None, 2), vec![0.3]);
        assert!(mix_tracks(&[0.1], None, 5).is_empty());
    }
}
