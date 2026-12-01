//! The whisper model, fetched from Hugging Face the first time the app
//! opens without it. Half a gigabyte or more: it is written beside its final
//! name and moved there only once every byte has arrived, so a download cut
//! short is never mistaken for a model.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

/// Where whisper.cpp's converted models live.
pub const BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

/// How often the progress is reported, at most.
const REPORT_EVERY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress {
    pub done: u64,
    /// `None` when the server does not say how big the file is.
    pub total: Option<u64>,
}

impl Progress {
    /// "120 de 547 MB", as the window shows it.
    pub fn text(&self) -> String {
        let mb = |bytes: u64| bytes / 1_000_000;
        match self.total {
            Some(total) => format!("{} de {} MB", mb(self.done), mb(total)),
            None => format!("{} MB", mb(self.done)),
        }
    }

    pub fn percent(&self) -> Option<u8> {
        self.total.filter(|t| *t > 0).map(|t| (self.done.min(t) * 100 / t) as u8)
    }
}

pub fn url_for(filename: &str) -> String {
    format!("{BASE_URL}{filename}")
}

fn partial_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

/// Downloads `filename` into `dest`, calling `on_progress` as it goes.
pub fn download(filename: &str, dest: &Path, mut on_progress: impl FnMut(Progress)) -> Result<()> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("no se pudo crear {}", dir.display()))?;
    }
    let url = url_for(filename);
    println!("[stt-md] downloading {url} → {}", dest.display());
    // No overall timeout: on a slow line the model takes a long while. A
    // connection that stops answering still fails, on the read timeout.
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(None)
        .build()?;
    let mut response = client
        .get(&url)
        .header("User-Agent", concat!("stt-md/", env!("CARGO_PKG_VERSION")))
        .send()
        .context("no se pudo conectar con Hugging Face")?;
    let status = response.status();
    anyhow::ensure!(status.is_success(), "Hugging Face respondió {status} para {filename}");

    let total = response.content_length();
    let part = partial_path(dest);
    let mut file = File::create(&part).with_context(|| format!("no se pudo escribir {}", part.display()))?;
    let mut progress = Progress { done: 0, total };
    on_progress(progress);
    let mut reported = Instant::now();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = response.read(&mut buf).context("la descarga se cortó")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).context("no se pudo escribir el modelo en el disco")?;
        progress.done += n as u64;
        if reported.elapsed() >= REPORT_EVERY {
            reported = Instant::now();
            on_progress(progress);
        }
    }
    file.sync_all()?;
    drop(file);
    if let Some(total) = total {
        anyhow::ensure!(
            progress.done == total,
            "la descarga quedó incompleta ({} de {total} bytes)",
            progress.done
        );
    }
    std::fs::rename(&part, dest).with_context(|| format!("no se pudo dejar el modelo en {}", dest.display()))?;
    on_progress(progress);
    println!("[stt-md] model downloaded: {} ({})", dest.display(), progress.text());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_reads_in_megabytes() {
        let p = Progress { done: 120_400_000, total: Some(547_000_000) };
        assert_eq!(p.text(), "120 de 547 MB");
        assert_eq!(p.percent(), Some(22));
        assert_eq!(Progress { done: 5_000_000, total: None }.text(), "5 MB");
        assert_eq!(Progress { done: 0, total: Some(0) }.percent(), None);
    }

    #[test]
    fn the_partial_file_sits_beside_the_model() {
        let dest = Path::new("models").join("ggml-large-v3-turbo-q5_0.bin");
        assert_eq!(partial_path(&dest), Path::new("models").join("ggml-large-v3-turbo-q5_0.bin.part"));
        assert_eq!(
            url_for("ggml-large-v3-turbo-q5_0.bin"),
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin"
        );
    }
}
