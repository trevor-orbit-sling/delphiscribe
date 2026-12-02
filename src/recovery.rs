use std::{
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone)]
pub struct Recovery {
    path: PathBuf,
    active: Arc<Mutex<u64>>,
    generation: u64,
}

#[derive(Deserialize, Serialize)]
struct SavedText {
    raw: String,
    text: String,
}

impl Recovery {
    pub fn new() -> Result<Self> {
        let state = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
            .context("Find the user state folder")?;
        Ok(Self::at(state.join("delphiscribe/last-dictation.json")))
    }

    fn at(path: PathBuf) -> Self {
        Self {
            path,
            active: Arc::new(Mutex::new(0)),
            generation: 0,
        }
    }

    pub fn start_session(&self) -> Self {
        let mut latest = self.active.lock().unwrap();
        *latest = latest.wrapping_add(1);
        Self {
            generation: *latest,
            ..self.clone()
        }
    }

    pub fn save(&self, raw: &str, text: &str) -> Result<()> {
        if raw.is_empty() && text.is_empty() {
            return Ok(());
        }
        let active = self.active.lock().unwrap();
        if self.generation != *active {
            return Ok(());
        }
        let parent = self.path.parent().context("Find the recovery folder")?;
        fs::create_dir_all(parent).context("Create the recovery folder")?;
        let mut file =
            tempfile::NamedTempFile::new_in(parent).context("Create recovery checkpoint")?;
        serde_json::to_writer(
            file.as_file_mut(),
            &SavedText {
                raw: raw.to_owned(),
                text: text.to_owned(),
            },
        )
        .context("Write recovery text")?;
        file.write_all(b"\n").context("Write recovery text")?;
        file.as_file().sync_all().context("Sync recovery text")?;
        file.persist(&self.path)
            .context("Replace recovery checkpoint")?;
        sync_directory(parent)?;
        Ok(())
    }

    pub fn load(&self, raw: bool) -> Result<Option<String>> {
        let data = match fs::read(&self.path) {
            Ok(data) => data,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("Read recovery checkpoint"),
        };
        let value: SavedText = serde_json::from_slice(&data).context("Read recovery text")?;
        Ok(Some(if raw { value.raw } else { value.text }))
    }

    pub fn clear(&self) -> Result<()> {
        match fs::remove_file(&self.path) {
            Ok(()) => {
                if let Some(parent) = self.path.parent() {
                    sync_directory(parent)?;
                }
                Ok(())
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).context("Clear saved recovery text"),
        }
    }
}

fn sync_directory(path: &Path) -> Result<()> {
    fs::File::open(path)
        .and_then(|directory| directory.sync_all())
        .context("Sync recovery directory")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_keeps_only_latest_text_and_can_be_cleared() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let recovery = Recovery::at(directory.path().join("state/last-dictation.json"));
        assert_eq!(recovery.load(false)?, None);
        recovery.save("hello", "Hello")?;
        recovery.save("hello again", "Hello again.")?;
        recovery.save("", "")?;
        assert_eq!(recovery.load(false)?.as_deref(), Some("Hello again."));
        assert_eq!(recovery.load(true)?.as_deref(), Some("hello again"));
        recovery.clear()?;
        recovery.clear()?;
        assert_eq!(recovery.load(false)?, None);
        Ok(())
    }

    #[test]
    fn late_write_from_previous_hold_preserves_the_newer_checkpoint() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let recovery = Recovery::at(directory.path().join("last.json"));
        let first = recovery.start_session();
        first.save("first", "First")?;
        let second = recovery.start_session();
        second.save("second", "Second")?;
        first.save("first again", "First again")?;
        assert_eq!(recovery.load(false)?.as_deref(), Some("Second"));
        Ok(())
    }
}
