use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{
    recovery::{state_path, sync_directory, write_private_json},
    settings::Settings,
};

pub const CAPACITY: usize = 30;

#[derive(Deserialize, Serialize)]
pub struct Entry {
    pub timestamp_ms: u64,
    pub raw: String,
    pub formatted: String,
}

impl Entry {
    pub fn new(raw: String, formatted: String) -> Self {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        Self {
            timestamp_ms,
            raw,
            formatted,
        }
    }
}

pub struct History(PathBuf);

impl History {
    pub fn new() -> Result<Self> {
        Ok(Self(state_path("history.json")?))
    }

    pub fn read(&self) -> Result<Vec<Entry>> {
        match File::open(&self.0) {
            Ok(file) => serde_json::from_reader(file).context("Read saved history"),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error).context("Open saved history"),
        }
    }

    pub fn save_if_enabled(&self, entry: Entry) -> Result<()> {
        let _lock = self.lock()?;
        if Settings::load()?.save_history {
            self.append(entry)?;
        }
        Ok(())
    }

    fn append(&self, entry: Entry) -> Result<()> {
        let mut entries = self.read()?;
        entries.insert(0, entry);
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp_ms));
        entries.truncate(CAPACITY);
        write_private_json(&self.0, &entries)
    }

    pub fn clear(&self) -> Result<()> {
        let _lock = self.lock()?;
        match fs::remove_file(&self.0) {
            Ok(()) => sync_directory(self.directory()?),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error).context("Clear dictation history"),
        }
    }

    fn directory(&self) -> Result<&Path> {
        self.0.parent().context("Find the history folder")
    }

    fn lock(&self) -> Result<File> {
        let directory = self.directory()?;
        fs::create_dir_all(directory).context("Create the history folder")?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(directory.join(".history.lock"))
            .context("Open the history lock")?;
        rustix::fs::flock(&lock, rustix::fs::FlockOperation::LockExclusive)
            .context("Lock dictation history")?;
        Ok(lock)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn keeps_recent_versions_in_a_private_file_and_clears_them() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let history = History(temp.path().join("history.json"));
        for index in (0..CAPACITY + 2).rev() {
            history.append(Entry {
                timestamp_ms: index as u64,
                raw: format!("original {index}"),
                formatted: format!("formatted {index}"),
            })?;
        }
        let entries = history.read()?;
        assert_eq!(entries.len(), CAPACITY);
        assert_eq!(entries[0].raw, format!("original {}", CAPACITY + 1));
        assert_eq!(entries[0].formatted, format!("formatted {}", CAPACITY + 1));
        assert_eq!(entries.last().unwrap().timestamp_ms, 2);
        assert_eq!(history.0.metadata()?.permissions().mode() & 0o777, 0o600);
        history.clear()?;
        assert!(history.read()?.is_empty());
        Ok(())
    }
}
