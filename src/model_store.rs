use std::{
    env,
    fs::{self, File, OpenOptions},
    io::{self, BufReader},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use tokio::{process::Command, time::sleep};

use crate::settings::DictationLanguage;

#[derive(Clone, Copy)]
pub struct ModelFile {
    pub title: &'static str,
    pub description: &'static str,
    pub filename: &'static str,
    pub download: Option<Download>,
}

#[derive(Clone, Copy)]
pub struct Download {
    pub url: &'static str,
    pub bytes: u64,
    sha256: &'static str,
}

pub const LIVE: ModelFile = ModelFile {
    title: "Parakeet Unified English",
    description: "Live English · Inserts words as you speak",
    filename: "parakeet-unified-en-0.6b-Q4_K_M.gguf",
    download: Some(Download {
        url: "https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/843b1b175ace04f5a89d379c79e2518c0d065b25/parakeet-unified-en-0.6b-Q4_K_M.gguf",
        bytes: 477_274_496,
        sha256: "a8bf3de2b393bd14ead5a858c3748d5e3b07a20fdeabdd3b498fba4f463fa929",
    }),
};

pub const STANDARD: ModelFile = ModelFile {
    title: "Cohere Transcribe",
    description: "Standard · English, Spanish, French, and Mandarin",
    filename: "cohere-transcribe-03-2026-Q4_K_M.gguf",
    download: Some(Download {
        url: "https://huggingface.co/handy-computer/cohere-transcribe-03-2026-gguf/resolve/7353b6040bdc1be9e5a3823d99d5fe12afe88264/cohere-transcribe-03-2026-Q4_K_M.gguf",
        bytes: 1_558_162_944,
        sha256: "0ea56826d8bd5d74b7143a4a04e022dc1bb75452cfae49d98b6acb0c1d16a1fb",
    }),
};

pub const TAIWAN: ModelFile = ModelFile {
    title: "Qwen3-ASR 0.6B",
    description: "Standard · Preferred for Mandarin (Traditional)",
    filename: "Qwen3-ASR-0.6B-Q4_K_M.gguf",
    download: Some(Download {
        url: "https://huggingface.co/handy-computer/Qwen3-ASR-0.6B-gguf/resolve/7e7c69a577fa2725dfedbe34b5e999336e30a19b/Qwen3-ASR-0.6B-Q4_K_M.gguf",
        bytes: 589_560_480,
        sha256: "5b58f32a58ffa2c8783e0b0963485623e286e6272d953dfc9e28bc3447dee0c0",
    }),
};

pub const WATTLE: ModelFile = ModelFile {
    title: "Wattle",
    description: "Standard · Australian English · Experimental",
    filename: "wattle-en-au-Q4_K_M.gguf",
    download: None,
};

pub const QUISPERX: ModelFile = ModelFile {
    title: "QuisperX Medium",
    description: "Standard · New Zealand English · Noncommercial weights",
    filename: "quisperx-medium-Q8_0.gguf",
    download: None,
};

pub const CATALOG: [ModelFile; 5] = [LIVE, STANDARD, WATTLE, QUISPERX, TAIWAN];

pub fn dictation_model(dir: &Path, live: bool, language: DictationLanguage) -> ModelFile {
    if live {
        LIVE
    } else {
        let regional = match language {
            DictationLanguage::AustralianEnglish => WATTLE,
            DictationLanguage::NewZealandEnglish => QUISPERX,
            DictationLanguage::TaiwanMandarin => TAIWAN,
            _ => return STANDARD,
        };
        if dir.join(regional.filename).is_file() {
            regional
        } else {
            STANDARD
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Status {
    Missing,
    Current,
    Local,
    BrokenLink,
}

pub fn directory() -> Result<PathBuf> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .context("Find your local data directory")?;
    Ok(data.join("delphiscribe/models"))
}

pub fn inspect(dir: &Path, model: ModelFile) -> Result<Status> {
    let path = dir.join(model.filename);
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(if path.is_symlink() {
                Status::BrokenLink
            } else {
                Status::Missing
            });
        }
        Err(error) => return Err(error).context("Read installed model"),
    };
    ensure!(
        metadata.is_file(),
        "The model path does not point to a file"
    );
    if let Some(download) = model.download
        && metadata.len() == download.bytes
        && checksum(&path)? == download.sha256
    {
        return Ok(Status::Current);
    }
    Ok(Status::Local)
}

fn checksum(path: &Path) -> Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut BufReader::new(File::open(path)?), &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

pub enum Progress {
    Bytes(u64),
    Verifying,
}

fn lock_model_folder(dir: &Path) -> Result<File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".download.lock"))?;
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive)
        .context("Another model operation is running. Try again when it finishes")?;
    Ok(lock)
}

pub fn remove(dir: &Path, model: ModelFile) -> Result<()> {
    let _lock = lock_model_folder(dir)?;
    let path = dir.join(model.filename);
    let file = path.symlink_metadata().context("Find the model file")?;
    ensure!(
        file.is_file() || file.is_symlink(),
        "The model path is not a file"
    );
    let result = std::process::Command::new("gio")
        .args(["trash", "--"])
        .arg(path)
        .output()
        .context("Open the desktop Trash with gio")?;
    ensure!(
        result.status.success(),
        "Could not move the model to Trash. {}",
        String::from_utf8_lossy(&result.stderr).trim(),
    );
    Ok(())
}

pub async fn install(
    dir: &Path,
    model: ModelFile,
    update: bool,
    cancel: &AtomicBool,
    progress: impl Fn(Progress),
) -> Result<()> {
    let download = model.download.context("This model is installed manually")?;
    fs::create_dir_all(dir).context("Create the model folder")?;
    let _lock = lock_model_folder(dir)?;
    let destination = dir.join(model.filename);
    match destination.symlink_metadata() {
        Ok(existing) if update => {
            ensure!(
                existing.file_type().is_file(),
                "The existing model must be a regular file to update it"
            );
        }
        Ok(_) => bail!("A model file is already present. Check installed models first"),
        Err(error) if !update && error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error).context("Check the model location"),
    }
    let staged = NamedTempFile::new_in(dir).context("Prepare the model download")?;
    let bytes = download.bytes.to_string();
    let mut child = Command::new("curl")
        .kill_on_drop(true)
        .args([
            "--disable",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--tlsv1.2",
            "--fail",
            "--location",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "15",
            "--speed-limit",
            "512",
            "--speed-time",
            "30",
            "--max-filesize",
            &bytes,
            "--output",
        ])
        .arg(staged.path())
        .arg(download.url)
        .spawn()
        .context("Start curl to download the model")?;
    loop {
        if cancel.load(Ordering::Relaxed) {
            child.kill().await?;
            bail!("Download cancelled");
        }
        if let Some(status) = child.try_wait()? {
            ensure!(
                status.success(),
                "Download failed. Check your connection and free disk space"
            );
            break;
        }
        progress(Progress::Bytes(fs::metadata(staged.path())?.len()));
        sleep(Duration::from_millis(250)).await;
    }
    progress(Progress::Verifying);
    tokio::task::block_in_place(|| {
        verify_and_install(staged, &destination, download, update, cancel)
    })
}

fn verify_and_install(
    staged: NamedTempFile,
    destination: &Path,
    download: Download,
    update: bool,
    cancel: &AtomicBool,
) -> Result<()> {
    ensure!(
        staged.as_file().metadata()?.len() == download.bytes
            && checksum(staged.path())? == download.sha256,
        "Model verification failed. Try downloading it again"
    );
    ensure!(!cancel.load(Ordering::Relaxed), "Download cancelled");
    staged.as_file().sync_all()?;
    if update {
        let old = destination
            .symlink_metadata()
            .context("Find the existing model")?;
        ensure!(
            old.file_type().is_file(),
            "The existing model must be a regular file to update it"
        );
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let mut backup = destination.as_os_str().to_owned();
        backup.push(format!(".previous-{stamp}"));
        fs::hard_link(destination, backup).context("Keep a backup of the previous model")?;
        staged.persist(destination).context("Replace the model")?;
    } else {
        staged
            .persist_noclobber(destination)
            .context("Install the model without replacing an existing file")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const FIXTURE: Download = Download {
        url: "",
        bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };

    #[test]
    fn regional_english_uses_the_matching_model_when_installed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for (language, model) in [
            (DictationLanguage::AustralianEnglish, WATTLE),
            (DictationLanguage::NewZealandEnglish, QUISPERX),
        ] {
            assert_eq!(
                dictation_model(dir.path(), false, language).filename,
                STANDARD.filename
            );
            fs::write(dir.path().join(model.filename), b"model fixture")?;
            assert_eq!(
                dictation_model(dir.path(), false, language).filename,
                model.filename
            );
        }
        assert_eq!(
            dictation_model(dir.path(), true, DictationLanguage::AustralianEnglish).filename,
            LIVE.filename
        );
        assert_eq!(
            dictation_model(dir.path(), false, DictationLanguage::English).filename,
            STANDARD.filename
        );
        Ok(())
    }

    #[test]
    fn verification_and_cancellation_preserve_an_existing_model() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let destination = dir.path().join("model.gguf");
        fs::write(&destination, b"old")?;
        for (bytes, cancelled) in [(b"bad", false), (b"abc", true)] {
            let mut staged = NamedTempFile::new_in(dir.path())?;
            staged.write_all(bytes)?;
            assert!(
                verify_and_install(
                    staged,
                    &destination,
                    FIXTURE,
                    true,
                    &AtomicBool::new(cancelled)
                )
                .is_err()
            );
            assert_eq!(fs::read(&destination)?, b"old");
            assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        }
        Ok(())
    }

    #[test]
    fn installs_fresh_without_clobbering_and_backs_up_an_update() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let destination = dir.path().join("model.gguf");
        let stage = || -> Result<NamedTempFile> {
            let mut file = NamedTempFile::new_in(dir.path())?;
            file.write_all(b"abc")?;
            Ok(file)
        };
        let cancel = AtomicBool::new(false);
        verify_and_install(stage()?, &destination, FIXTURE, false, &cancel)?;
        assert_eq!(fs::read(&destination)?, b"abc");
        fs::write(&destination, b"old")?;
        assert!(verify_and_install(stage()?, &destination, FIXTURE, false, &cancel).is_err());
        assert_eq!(fs::read(&destination)?, b"old");
        verify_and_install(stage()?, &destination, FIXTURE, true, &cancel)?;
        assert_eq!(fs::read(&destination)?, b"abc");
        let backup = fs::read_dir(dir.path())?
            .flatten()
            .find(|file| {
                file.file_name()
                    .to_string_lossy()
                    .starts_with("model.gguf.previous-")
            })
            .context("Find the previous model")?;
        assert_eq!(fs::read(backup.path())?, b"old");
        Ok(())
    }
}
