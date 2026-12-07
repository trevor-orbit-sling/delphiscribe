use std::{
    collections::HashSet,
    env, fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

use crate::{app_styles::AppStyles, profile::Profile, snippets::Snippet, sounds::ChimeSet};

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
    Custom,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayStyle {
    #[default]
    Wave,
    Silk,
    Embers,
    Pills,
    Pulse,
}

pub const DEFAULT_CUSTOM_COLOR: &str = "#80e2ff";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupContext {
    #[default]
    Off,
    LastWord,
    Nearby,
    WholeField,
}

/// Which downloaded cleanup model the service starts for Clean and Email.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CleanupModel {
    #[default]
    Small,
    Large,
    Off,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum DictationLanguage {
    #[default]
    English,
    AustralianEnglish,
    NewZealandEnglish,
    Spanish,
    French,
    TaiwanMandarin,
}

impl DictationLanguage {
    pub const ALL: [Self; 6] = [
        Self::English,
        Self::AustralianEnglish,
        Self::NewZealandEnglish,
        Self::Spanish,
        Self::French,
        Self::TaiwanMandarin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::AustralianEnglish => "English (Australia)",
            Self::NewZealandEnglish => "English (New Zealand)",
            Self::Spanish => "Spanish",
            Self::French => "French",
            Self::TaiwanMandarin => "Mandarin (Traditional)",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::English | Self::AustralianEnglish | Self::NewZealandEnglish => "en",
            Self::Spanish => "es",
            Self::French => "fr",
            Self::TaiwanMandarin => "zh",
        }
    }

    pub fn is_english(self) -> bool {
        self.code() == "en"
    }

    pub fn supports_live(self) -> bool {
        matches!(self, Self::English | Self::AustralianEnglish)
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peripheral_hotkey: Option<String>,
    pub language: DictationLanguage,
    pub device: Option<String>,
    pub profile: Option<Profile>,
    pub cleanup_context: CleanupContext,
    pub cleanup_model: CleanupModel,
    pub live_english: bool,
    pub live_corrections: bool,
    pub auto_insert: bool,
    pub save_history: bool,
    pub sounds: bool,
    pub chime_set: ChimeSet,
    pub sound_volume: u8,
    pub theme: Theme,
    pub overlay_color: OverlayColor,
    pub overlay_custom_color: String,
    pub overlay_style: OverlayStyle,
    pub live_feedback: bool,
    pub suggest_words: bool,
    pub custom_words: Vec<CustomWord>,
    pub app_styles: AppStyles,
    pub snippets: Vec<Snippet>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "F8".into(),
            toggle_hotkey: None,
            peripheral_hotkey: None,
            language: DictationLanguage::English,
            device: None,
            profile: None,
            cleanup_context: CleanupContext::Off,
            cleanup_model: CleanupModel::Small,
            live_english: false,
            live_corrections: false,
            auto_insert: true,
            save_history: false,
            sounds: true,
            chime_set: ChimeSet::CabinCall,
            sound_volume: 55,
            theme: Theme::System,
            overlay_color: OverlayColor::Ice,
            overlay_custom_color: DEFAULT_CUSTOM_COLOR.into(),
            overlay_style: OverlayStyle::Wave,
            live_feedback: true,
            suggest_words: false,
            custom_words: Vec::new(),
            app_styles: AppStyles::default(),
            snippets: Vec::new(),
        }
    }
}

impl Settings {
    pub fn config_directory() -> Result<PathBuf> {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .context("Find the user configuration folder")
    }

    pub fn path() -> Result<PathBuf> {
        Ok(Self::config_directory()?.join("delphiscribe/settings.json"))
    }

    pub fn load() -> Result<Self> {
        Self::load_from(&Self::path()?)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    pub fn same_shortcuts(&self, other: &Self) -> bool {
        self.hotkey == other.hotkey
            && self.toggle_hotkey == other.toggle_hotkey
            && self.peripheral_hotkey == other.peripheral_hotkey
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            parse_hex_color(&self.overlay_custom_color).is_some(),
            "Choose a custom color like #80e2ff."
        );
        ensure!(
            !self.live_english || self.language.supports_live(),
            "Choose Standard dictation for this language."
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
        if let Some(peripheral) = &self.peripheral_hotkey {
            ensure!(
                valid_value(peripheral, 100),
                "Choose a valid peripheral shortcut."
            );
            ensure!(
                !peripheral.eq_ignore_ascii_case(&self.hotkey)
                    && !self
                        .toggle_hotkey
                        .as_deref()
                        .is_some_and(|toggle| peripheral.eq_ignore_ascii_case(toggle)),
                "Choose a different key for the peripheral shortcut."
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
        crate::snippets::validate(&self.snippets)
    }

    fn load_from(path: &Path) -> Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error).context("Read settings"),
        };
        let raw: serde_json::Value =
            serde_json::from_slice(&bytes).context("Read settings JSON")?;
        // Older versions stored a single glow toggle. Embers is its replacement.
        let legacy_glow = raw.get("overlay_style").is_none()
            && raw.get("overlay_particles") == Some(&serde_json::Value::Bool(true));
        let mut settings: Self = serde_json::from_value(raw).context("Read settings JSON")?;
        if legacy_glow {
            settings.overlay_style = OverlayStyle::Embers;
        }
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

/// Parses `#rrggbb` into its red, green and blue bytes.
pub fn parse_hex_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|character| character.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |index: usize| u8::from_str_radix(&hex[index..index + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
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
    fn taiwan_mandarin_settings_keep_the_language_and_shortcut() -> Result<()> {
        let settings: Settings =
            serde_json::from_str(r#"{"language":"taiwan_mandarin","hotkey":"Pause"}"#)?;
        settings.validate()?;
        assert_eq!(settings.language, DictationLanguage::TaiwanMandarin);
        assert_eq!(settings.hotkey, "Pause");
        Ok(())
    }

    #[test]
    fn older_settings_default_to_the_small_cleanup_model() -> Result<()> {
        let settings: Settings = serde_json::from_str(r#"{"hotkey":"F8"}"#)?;
        assert_eq!(settings.cleanup_model, CleanupModel::Small);
        let settings: Settings = serde_json::from_str(r#"{"cleanup_model":"off"}"#)?;
        assert_eq!(settings.cleanup_model, CleanupModel::Off);
        Ok(())
    }

    #[test]
    fn the_old_glow_toggle_becomes_embers() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("settings.json");
        fs::write(&path, r#"{"overlay_particles":true}"#)?;
        assert_eq!(
            Settings::load_from(&path)?.overlay_style,
            OverlayStyle::Embers
        );
        fs::write(
            &path,
            r#"{"overlay_particles":true,"overlay_style":"silk"}"#,
        )?;
        assert_eq!(
            Settings::load_from(&path)?.overlay_style,
            OverlayStyle::Silk
        );
        fs::write(&path, r#"{"overlay_particles":false}"#)?;
        assert_eq!(
            Settings::load_from(&path)?.overlay_style,
            OverlayStyle::Wave
        );
        Ok(())
    }

    #[test]
    fn custom_colors_must_be_six_digit_hex() {
        assert_eq!(parse_hex_color("#80E2ff"), Some([0x80, 0xe2, 0xff]));
        for bad in ["80e2ff", "#80e2f", "#80e2fg", "#80e2ff0", ""] {
            assert_eq!(parse_hex_color(bad), None, "{bad}");
        }
        let settings = Settings {
            overlay_custom_color: "red".into(),
            ..Settings::default()
        };
        assert!(settings.validate().is_err());
    }

    #[test]
    fn configuration_round_trips_and_an_invalid_save_preserves_it() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("delphiscribe").join("settings.json");
        assert_eq!(Settings::load_from(&path)?, Settings::default());

        let mut settings = Settings {
            theme: Theme::Dark,
            overlay_color: OverlayColor::Custom,
            overlay_custom_color: "#ff8800".into(),
            overlay_style: OverlayStyle::Pulse,
            sounds: false,
            auto_insert: false,
            peripheral_hotkey: Some("F13".into()),
            custom_words: vec![CustomWord {
                word: "DelphiScribe".into(),
                heard_as: Some("Delphi scribe".into()),
            }],
            ..Settings::default()
        };
        settings.save_to(&path)?;
        assert_eq!(Settings::load_from(&path)?, settings);

        settings.toggle_hotkey = Some("F9".into());
        for key in ["f8", "f9"] {
            settings.peripheral_hotkey = Some(key.into());
            assert!(settings.save_to(&path).is_err());
        }
        settings.peripheral_hotkey = Some("F13".into());

        settings.custom_words.push(CustomWord {
            word: "Delphi Scribe".into(),
            heard_as: None,
        });
        assert!(settings.save_to(&path).is_err());
        assert_eq!(Settings::load_from(&path)?.custom_words.len(), 1);
        Ok(())
    }

    #[test]
    fn snippets_and_app_styles_round_trip_exactly() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("settings.json");
        let mut settings = Settings {
            app_styles: AppStyles {
                terminal: Some(Profile::Clean),
                chat: Some(Profile::Literal),
                ..AppStyles::default()
            },
            snippets: vec![
                Snippet {
                    cue: "sign off".into(),
                    expansion: "Kind regards,\n\tTrevor \u{1F44B}\n".into(),
                    enabled: true,
                },
                Snippet {
                    cue: "my phone".into(),
                    expansion: "0400 000 000".into(),
                    enabled: false,
                },
            ],
            ..Settings::default()
        };
        settings.save_to(&path)?;
        assert_eq!(Settings::load_from(&path)?, settings);

        settings.snippets.push(Snippet {
            cue: "Sign off.".into(),
            expansion: "Duplicate".into(),
            enabled: true,
        });
        assert!(settings.save_to(&path).is_err());
        assert_eq!(Settings::load_from(&path)?.snippets.len(), 2);
        Ok(())
    }

    #[test]
    fn older_settings_files_load_without_snippets_or_app_styles() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("settings.json");
        fs::write(
            &path,
            r#"{"hotkey":"F8","profile":"email","custom_words":[{"word":"Benchy"}]}"#,
        )?;
        let settings = Settings::load_from(&path)?;
        assert_eq!(settings.profile, Some(Profile::Email));
        assert_eq!(settings.app_styles, AppStyles::default());
        assert!(settings.snippets.is_empty());

        fs::write(
            &path,
            r#"{"app_styles":{"terminal":"clean"},"snippets":[{"cue":"thanks","expansion":"Thanks!"}]}"#,
        )?;
        let settings = Settings::load_from(&path)?;
        assert_eq!(settings.app_styles.terminal, Some(Profile::Clean));
        assert!(settings.snippets[0].enabled);
        Ok(())
    }
}
