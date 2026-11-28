use anyhow::{anyhow, Context, Result};
use crossbeam_channel::{bounded, Receiver};
use screencapturekit::prelude::*;
use screencapturekit::recording_output::{
    RecordingCallbacks, SCRecordingOutput, SCRecordingOutputCodec, SCRecordingOutputConfiguration,
    SCRecordingOutputFileType,
};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Widest frame written to the file. Shared screens are read, not admired:
/// 1920 px keeps a slide or a code window legible.
pub const MAX_VIDEO_WIDTH: u32 = 1920;

/// SCRecordingOutput picks its own bitrate, so frame rate is the main lever
/// left on size. Measured on the same screen: 1.5 Mbps at 10 fps, 0.9 Mbps at
/// 5 — about 6–7 MB a minute — and 5 fps still follows a cursor or a scroll.
pub const VIDEO_FPS: u32 = 5;

/// How long `stop()` waits for AVFoundation to close the file. Finalizing
/// writes the `moov` atom; without it the mp4 doesn't open.
const FINISH_TIMEOUT: Duration = Duration::from_secs(15);

/// The main display recorded straight to an HEVC mp4, image only.
///
/// This is its own SCStream, separate from the system-audio tap that feeds
/// Whisper: the tap gets restarted when it goes quiet, and restarting this one
/// would cut the video into pieces. Encoding happens in SCRecordingOutput
/// (VideoToolbox, on the media engine), so no frame passes through this process.
///
/// No audio on purpose. Asked for system audio and microphone, SCRecordingOutput
/// wrote a single track that measured as the system audio alone, without the
/// voice the mic WAV had. The sound is added afterwards from the same mic and
/// system WAVs Whisper transcribes (see `video_mux`), so the video always
/// carries both sides of the call.
pub struct ScreenVideoCapture {
    stream: SCStream,
    recording: SCRecordingOutput,
    path: PathBuf,
    finished: Receiver<Result<(), String>>,
}

unsafe impl Send for ScreenVideoCapture {}

/// Output size for a display, capped at [`MAX_VIDEO_WIDTH`] and kept even —
/// HEVC rejects odd dimensions.
pub fn scaled_size(width: u32, height: u32) -> (u32, u32) {
    let (w, h) = if width > MAX_VIDEO_WIDTH {
        let h = (height as u64 * MAX_VIDEO_WIDTH as u64 / width as u64) as u32;
        (MAX_VIDEO_WIDTH, h)
    } else {
        (width, height)
    };
    (w & !1, h & !1)
}

impl ScreenVideoCapture {
    pub fn start(path: &Path) -> Result<Self> {
        let content = SCShareableContent::get()
            .context("no se pudo enumerar la pantalla (falta el permiso de Grabación de pantalla)")?;
        let display = content
            .displays()
            .into_iter()
            .next()
            .context("no hay pantalla disponible para grabar")?;
        // SCDisplay reports points; ×2 is the Retina pixel size, which the
        // cap then brings down to MAX_VIDEO_WIDTH.
        let (width, height) = scaled_size(display.width() * 2, display.height() * 2);

        let filter = SCContentFilter::create()
            .with_display(&display)
            .with_excluding_windows(&[])
            .build();
        let config = SCStreamConfiguration::new()
            .with_width(width)
            .with_height(height)
            .with_fps(VIDEO_FPS)
            .with_shows_cursor(true)
            .with_captures_audio(false);

        let rec_config = SCRecordingOutputConfiguration::new()
            .with_output_url(path)
            .with_video_codec(SCRecordingOutputCodec::HEVC)
            .with_output_file_type(SCRecordingOutputFileType::MP4);

        let (done_tx, done_rx) = bounded::<Result<(), String>>(1);
        let fail_tx = done_tx.clone();
        let callbacks = RecordingCallbacks::new()
            .on_fail(move |e| {
                eprintln!("[stt-md] screen recording failed: {e}");
                let _ = fail_tx.try_send(Err(e));
            })
            .on_finish(move || {
                let _ = done_tx.try_send(Ok(()));
            });
        let recording = SCRecordingOutput::new_with_delegate(&rec_config, callbacks)
            .ok_or_else(|| anyhow!("grabar video necesita macOS 15 o posterior"))?;

        let stream = SCStream::new(&filter, &config);
        stream
            .add_recording_output(&recording)
            .map_err(|e| anyhow!("no se pudo preparar la grabación de pantalla: {e}"))?;
        stream
            .start_capture()
            .context("no se pudo iniciar la grabación de pantalla")?;

        println!(
            "[stt-md] screen video {width}x{height} @ {VIDEO_FPS} fps → {}",
            path.display()
        );
        Ok(Self {
            stream,
            recording,
            path: path.to_path_buf(),
            finished: done_rx,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Stops the stream and waits until the file is closed and playable.
    pub fn stop(self) -> Result<PathBuf> {
        let _ = self.stream.stop_capture();
        let outcome = self.finished.recv_timeout(FINISH_TIMEOUT);
        let _ = self.stream.remove_recording_output(&self.recording);
        match outcome {
            Ok(Ok(())) => Ok(self.path),
            Ok(Err(e)) => Err(anyhow!("la grabación de pantalla falló: {e}")),
            Err(_) if self.path.exists() => {
                eprintln!("[stt-md] screen recording did not report finishing; keeping the file");
                Ok(self.path)
            }
            Err(_) => Err(anyhow!("la grabación de pantalla no dejó archivo")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retina_displays_are_capped_and_keep_their_aspect() {
        assert_eq!(scaled_size(3024, 1964), (1920, 1246));
        assert_eq!(scaled_size(5120, 2880), (1920, 1080));
    }

    #[test]
    fn small_displays_keep_their_size_with_even_sides() {
        assert_eq!(scaled_size(1280, 800), (1280, 800));
        assert_eq!(scaled_size(1365, 767), (1364, 766));
    }
}
