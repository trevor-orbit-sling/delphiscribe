//! Counts how often the tip after an insertion has been shown. The count lives
//! in the state folder, not settings, because the service updates it while the
//! settings window may be editing settings.

use std::{fs, path::Path};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::{
    recovery::{state_path, write_private_json},
    settings::Settings,
};

#[derive(Default, Deserialize, Serialize)]
struct Counts {
    #[serde(default)]
    insert_tip_shown: u32,
}

const FILE: &str = "tips.json";

/// How many times the tip has been shown.
pub fn shown() -> u32 {
    state_path(FILE).map_or(0, |path| read(&path).insert_tip_shown)
}

/// Whether to show the tip after this insertion. Counts it when shown.
pub fn take_insert_tip(settings: &Settings) -> Result<bool> {
    take_at(&state_path(FILE)?, settings)
}

fn take_at(path: &Path, settings: &Settings) -> Result<bool> {
    let mut counts = read(path);
    if !settings.shows_insert_tip(counts.insert_tip_shown) {
        return Ok(false);
    }
    counts.insert_tip_shown = counts.insert_tip_shown.saturating_add(1);
    write_private_json(path, &counts)?;
    Ok(true)
}

fn read(path: &Path) -> Counts {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::INSERT_TIP_LIMIT;

    #[test]
    fn the_tip_stops_after_the_limit_unless_turned_on() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("state").join(FILE);
        let mut settings = Settings::default();
        for _ in 0..INSERT_TIP_LIMIT {
            assert!(take_at(&path, &settings)?);
        }
        assert!(!take_at(&path, &settings)?);
        assert_eq!(read(&path).insert_tip_shown, INSERT_TIP_LIMIT);
        settings.insert_tip = Some(true);
        assert!(take_at(&path, &settings)?);
        settings.insert_tip = Some(false);
        let fresh = directory.path().join("other").join(FILE);
        assert!(!take_at(&fresh, &settings)?);
        Ok(())
    }
}
