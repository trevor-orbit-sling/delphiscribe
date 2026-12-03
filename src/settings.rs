use std::{
    collections::HashSet,
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::profile::Profile;

pub const MAX_CUSTOM_WORDS: usize = 128;
pub const MAX_CUSTOM_WORD_LENGTH: usize = 100;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayColor {
    #[default]
    Ice,
    Mint,
    Amber,
    Orchid,
    Rainbow,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupContext {
    #[default]
    Off,
    LastWord,
    Nearby,
    WholeField,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum DictationLanguage {
    #[default]
    English,
    Spanish,
    French,
    TaiwanMandarin,
}

impl DictationLanguage {
    pub const ALL: [Self; 4] = [
        Self::English,
        Self::Spanish,
        Self::French,
        Self::TaiwanMandarin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Spanish => "Spanish",
            Self::French => "French",
            Self::TaiwanMandarin => "Mandarin (Traditional)",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Spanish => "es",
            Self::French => "fr",
            Self::TaiwanMandarin => "zh",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomWord {
    pub word: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard_as: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub hotkey: String,
    pub toggle_hotkey: Option<String>,
    pub language: DictationLanguage,
    pub device: Option<String>,
    pub profile: Option<Profile>,
    pub cleanup_context: CleanupContext,
    pub live_english: bool,
    pub auto_insert: bool,
    pub sounds: bool,
    pub sound_volume: u8,
    pub theme: Theme,
    pub overlay_color: OverlayColor,
    pub overlay_particles: bool,
    pub live_feedback: bool,
    pub suggest_words: bool,
    pub custom_words: Vec<CustomWord>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "F8".into(),
            toggle_hotkey: None,
            language: DictationLanguage::English,
            device: None,
            profile: None,
            cleanup_context: CleanupContext::Off,
            live_english: false,
            auto_insert: true,
            sounds: true,
            sound_volume: 55,
            theme: Theme::System,
            overlay_color: OverlayColor::Ice,
            overlay_particles: false,
            live_feedback: true,
            suggest_words: false,
            custom_words: Vec::new(),
        }
    }
}

impl Settings {
    pub fn path() -> Result<PathBuf> {
        let config = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .context("Find the user configuration folder")?;
        Ok(config.join("delphiscribe/settings.json"))
    }

    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path()?)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.live_english || self.language == DictationLanguage::English,
            "Choose Standard dictation for Spanish, French, or Mandarin."
        );
        ensure!(valid_value(&self.hotkey, 100), "Choose a valid shortcut.");
        if let Some(toggle) = &self.toggle_hotkey {
            ensure!(
                valid_value(toggle, 100),
                "Choose a valid start/stop shortcut."
            );
            ensure!(
                !self.hotkey.eq_ignore_ascii_case(toggle),
                "Choose different keys for hold-to-talk and start/stop."
            );
        }
        if let Some(device) = &self.device {
            ensure!(valid_value(device, 512), "Choose a valid microphone.");
        }
        ensure!(self.sound_volume <= 100, "Choose a volume from 0 to 100%.");
        ensure!(
            self.custom_words.len() <= MAX_CUSTOM_WORDS,
            "Use at most {MAX_CUSTOM_WORDS} custom words."
        );

        let mut spellings = HashSet::new();
        let mut alternatives = HashSet::new();
        for entry in &self.custom_words {
            ensure!(
                valid_value(&entry.word, MAX_CUSTOM_WORD_LENGTH),
                "Enter a spelling of 1–{MAX_CUSTOM_WORD_LENGTH} characters."
            );
            ensure!(
                spellings.insert(entry.word.to_lowercase()),
                "“{}” already has an entry. Edit the existing word to make changes.",
                entry.word
            );
            if let Some(heard_as) = &entry.heard_as {
                ensure!(
                    valid_value(heard_as, MAX_CUSTOM_WORD_LENGTH),
                    "Use 1–{MAX_CUSTOM_WORD_LENGTH} characters for the heard-as spelling."
                );
                ensure!(
                    alternatives.insert(heard_as.to_lowercase()),
                    "“{heard_as}” is already a heard-as spelling."
                );
            }
        }
        ensure!(
            alternatives.is_disjoint(&spellings),
            "A heard-as spelling must differ from all preferred spellings."
        );
        Ok(())
    }

    fn load_from(path: &Path) -> Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error).context("Read settings"),
        };
        let settings: Self = serde_json::from_slice(&bytes).context("Read settings JSON")?;
        settings.validate()?;
        Ok(settings)
    }

    fn save_to(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let parent = path.parent().context("Find the settings folder")?;
        fs::create_dir_all(parent).context("Create the settings folder")?;
        let mut file = tempfile::NamedTempFile::new_in(parent).context("Create a settings file")?;
        serde_json::to_writer_pretty(file.as_file_mut(), self).context("Write settings")?;
        file.write_all(b"\n").context("Write settings")?;
        file.as_file().sync_all().context("Sync settings")?;
        file.persist(path).context("Replace settings")?;
        Ok(())
    }
}

fn valid_value(value: &str, max_length: usize) -> bool {
    !value.is_empty()
        && value == value.trim()
        && value.chars().count() <= max_length
        && value.chars().all(|character| !character.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_round_trips_and_an_invalid_save_preserves_it() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("delphiscribe").join("settings.json");
        assert_eq!(Settings::load_from(&path)?, Settings::default());

        let mut settings = Settings {
            theme: Theme::Dark,
            overlay_color: OverlayColor::Rainbow,
            overlay_particles: true,
            sounds: false,
            auto_insert: false,
            custom_words: vec![CustomWord {
                word: "DelphiScribe".into(),
                heard_as: Some("Delphi scribe".into()),
            }],
            ..Settings::default()
        };
        settings.save_to(&path)?;
        assert_eq!(Settings::load_from(&path)?, settings);

        settings.custom_words.push(CustomWord {
            word: "Delphi Scribe".into(),
            heard_as: None,
        });
        assert!(settings.save_to(&path).is_err());
        assert_eq!(Settings::load_from(&path)?.custom_words.len(), 1);
        Ok(())
    }
}
