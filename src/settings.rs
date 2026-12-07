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
    /// The dictation key. A quick tap starts and stops recording; holding it
    /// records until release.
    pub hotkey: String,
    /// The voice editing key. `None` until chosen or detected; see
    /// `Settings::load_resolved`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit_hotkey: Option<String>,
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
    /// The tip shown after inserting. `None` shows it for the first
    /// `INSERT_TIP_LIMIT` insertions only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insert_tip: Option<bool>,
}

/// How many insertions show the tip before it stops by itself.
pub const INSERT_TIP_LIMIT: u32 = 20;

/// Keys filled in by detection because the settings file did not name them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetectedKeys {
    pub dictation: Option<String>,
    pub edit: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: DEFAULT_HOTKEY.into(),
            edit_hotkey: None,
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
            insert_tip: None,
        }
    }
}

pub const DEFAULT_HOTKEY: &str = "F8";
pub const DEFAULT_EDIT_HOTKEY: &str = "F9";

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

    /// Load settings and fill a dictation or edit key the file does not name
    /// with one detected on this computer. The same environment always gives
    /// the same result, so a reload compares equal to an earlier one.
    pub fn load_resolved(keys: &crate::shortcuts::KeyEnvironment) -> Result<(Self, DetectedKeys)> {
        Self::load_resolved_from(&Self::path()?, keys)
    }

    fn load_resolved_from(
        path: &Path,
        keys: &crate::shortcuts::KeyEnvironment,
    ) -> Result<(Self, DetectedKeys)> {
        let (mut settings, named) = Self::load_with_presence(path)?;
        let mut detected = DetectedKeys::default();
        if !named.hotkey {
            let taken: Vec<&str> = settings
                .peripheral_hotkey
                .iter()
                .chain(&settings.edit_hotkey)
                .map(String::as_str)
                .collect();
            let key = keys.detect(crate::shortcuts::DICTATION_CANDIDATES, &taken);
            settings.hotkey.clone_from(&key);
            detected.dictation = Some(key);
        }
        if settings.edit_hotkey.is_none() {
            let mut taken = vec![settings.hotkey.as_str()];
            taken.extend(settings.peripheral_hotkey.as_deref());
            let key = keys.detect(crate::shortcuts::EDIT_CANDIDATES, &taken);
            settings.edit_hotkey = Some(key.clone());
            detected.edit = Some(key);
        }
        settings.validate()?;
        Ok((settings, detected))
    }

    /// The edit key, or the documented default before detection has run.
    pub fn edit_key(&self) -> &str {
        self.edit_hotkey.as_deref().unwrap_or(DEFAULT_EDIT_HOTKEY)
    }

    /// Whether to show the tip after this many earlier insertions.
    pub fn shows_insert_tip(&self, shown: u32) -> bool {
        self.insert_tip.unwrap_or(shown < INSERT_TIP_LIMIT)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    pub fn same_shortcuts(&self, other: &Self) -> bool {
        self.hotkey == other.hotkey
            && self.edit_hotkey == other.edit_hotkey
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
        if let Some(edit) = &self.edit_hotkey {
            ensure!(valid_value(edit, 100), "Choose a valid edit key.");
            ensure!(
                !self.hotkey.eq_ignore_ascii_case(edit),
                "Choose different keys for dictation and editing."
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
                        .edit_hotkey
                        .as_deref()
                        .is_some_and(|edit| peripheral.eq_ignore_ascii_case(edit)),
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
        Ok(Self::load_with_presence(path)?.0)
    }

    fn load_with_presence(path: &Path) -> Result<(Self, NamedKeys)> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok((Self::default(), NamedKeys::default()));
            }
            Err(error) => return Err(error).context("Read settings"),
        };
        let mut raw: serde_json::Value =
            serde_json::from_slice(&bytes).context("Read settings JSON")?;
        // Older versions stored a single glow toggle. Embers is its replacement.
        let legacy_glow = raw.get("overlay_style").is_none()
            && raw.get("overlay_particles") == Some(&serde_json::Value::Bool(true));
        migrate_toggle_hotkey(&mut raw);
        let named = NamedKeys {
            hotkey: raw.get("hotkey").is_some_and(serde_json::Value::is_string),
        };
        let mut settings: Self = serde_json::from_value(raw).context("Read settings JSON")?;
        if legacy_glow {
            settings.overlay_style = OverlayStyle::Embers;
        }
        settings.validate()?;
        Ok((settings, named))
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

#[derive(Default)]
struct NamedKeys {
    hotkey: bool,
}

/// Before voice editing there were two recording keys: hold-to-talk
/// (`hotkey`) and start/stop (`toggle_hotkey`). Every key now supports both a
/// tap and a hold, so the start/stop key is free. It becomes the edit key when
/// no edit key is saved yet, which keeps a key the user already reaches for.
/// Otherwise it is dropped. A start/stop key equal to another key is dropped.
fn migrate_toggle_hotkey(raw: &mut serde_json::Value) {
    let Some(object) = raw.as_object_mut() else {
        return;
    };
    let Some(toggle) = object.remove("toggle_hotkey") else {
        return;
    };
    let Some(toggle) = toggle.as_str().map(str::trim).filter(|key| !key.is_empty()) else {
        return;
    };
    let has_edit = object
        .get("edit_hotkey")
        .is_some_and(serde_json::Value::is_string);
    let same_as = |name: &str| {
        object
            .get(name)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|key| key.eq_ignore_ascii_case(toggle))
    };
    if !has_edit && !same_as("hotkey") && !same_as("peripheral_hotkey") {
        let toggle = toggle.to_owned();
        object.insert("edit_hotkey".into(), toggle.into());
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

        settings.edit_hotkey = Some("F9".into());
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

    use crate::shortcuts::KeyEnvironment;

    fn load_json(json: &str, keys: &KeyEnvironment) -> Result<(Settings, DetectedKeys)> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("settings.json");
        fs::write(&path, json)?;
        Settings::load_resolved_from(&path, keys)
    }

    #[test]
    fn the_old_start_stop_key_becomes_the_edit_key() -> Result<()> {
        let keys = KeyEnvironment::default();
        // Trevor's settings before voice editing.
        let (settings, detected) =
            load_json(r#"{"hotkey":"Pause","toggle_hotkey":"Scroll_Lock"}"#, &keys)?;
        assert_eq!(settings.hotkey, "Pause");
        assert_eq!(settings.edit_hotkey.as_deref(), Some("Scroll_Lock"));
        assert_eq!(detected, DetectedKeys::default());

        // An edit key that is already saved wins, and the old key is dropped.
        let (settings, _) = load_json(
            r#"{"hotkey":"F8","toggle_hotkey":"F10","edit_hotkey":"F9"}"#,
            &keys,
        )?;
        assert_eq!(settings.edit_hotkey.as_deref(), Some("F9"));

        // A disabled start/stop key leaves the edit key to detection.
        let (settings, detected) = load_json(r#"{"hotkey":"Pause","toggle_hotkey":null}"#, &keys)?;
        assert_eq!(settings.edit_hotkey.as_deref(), Some("Scroll_Lock"));
        assert_eq!(detected.edit.as_deref(), Some("Scroll_Lock"));

        // Saving writes the edit key and never the old field.
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("settings.json");
        fs::write(&path, r#"{"hotkey":"Pause","toggle_hotkey":"Scroll_Lock"}"#)?;
        Settings::load_from(&path)?.save_to(&path)?;
        let written = fs::read_to_string(&path)?;
        assert!(written.contains(r#""edit_hotkey": "Scroll_Lock""#));
        assert!(!written.contains("toggle_hotkey"));
        Ok(())
    }

    #[test]
    fn a_start_stop_key_equal_to_another_key_is_dropped() -> Result<()> {
        let keys = KeyEnvironment::default();
        let (settings, detected) = load_json(r#"{"hotkey":"F8","toggle_hotkey":"f8"}"#, &keys)?;
        assert_eq!(settings.edit_hotkey.as_deref(), Some("Scroll_Lock"));
        assert!(detected.edit.is_some());
        let (settings, _) = load_json(
            r#"{"hotkey":"F8","toggle_hotkey":"F13","peripheral_hotkey":"F13"}"#,
            &keys,
        )?;
        assert_eq!(settings.edit_hotkey.as_deref(), Some("Scroll_Lock"));
        assert_eq!(settings.peripheral_hotkey.as_deref(), Some("F13"));
        Ok(())
    }

    #[test]
    fn fresh_settings_detect_both_keys() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let missing = temp.path().join("settings.json");
        let keys = KeyEnvironment::default();
        let (settings, detected) = Settings::load_resolved_from(&missing, &keys)?;
        assert_eq!(settings.hotkey, "F8");
        assert_eq!(settings.edit_hotkey.as_deref(), Some("Scroll_Lock"));
        assert_eq!(detected.dictation.as_deref(), Some("F8"));
        assert_eq!(detected.edit.as_deref(), Some("Scroll_Lock"));

        // A saved dictation key is kept and never offered as the edit key.
        let (settings, detected) = load_json(r#"{"hotkey":"Scroll_Lock"}"#, &keys)?;
        assert_eq!(settings.hotkey, "Scroll_Lock");
        assert_eq!(settings.edit_hotkey.as_deref(), Some("Pause"));
        assert_eq!(detected.dictation, None);

        // Loading again gives the same result, so a save check compares equal.
        assert_eq!(load_json(r#"{"hotkey":"Scroll_Lock"}"#, &keys)?.0, settings);
        Ok(())
    }

    #[test]
    fn the_insert_tip_shows_for_the_first_insertions_unless_chosen() {
        let mut settings = Settings::default();
        assert!(settings.shows_insert_tip(0));
        assert!(settings.shows_insert_tip(INSERT_TIP_LIMIT - 1));
        assert!(!settings.shows_insert_tip(INSERT_TIP_LIMIT));
        settings.insert_tip = Some(true);
        assert!(settings.shows_insert_tip(500));
        settings.insert_tip = Some(false);
        assert!(!settings.shows_insert_tip(0));
    }

    #[test]
    fn dictation_and_edit_keys_must_differ() {
        let settings = Settings {
            hotkey: "Pause".into(),
            edit_hotkey: Some("pause".into()),
            ..Settings::default()
        };
        assert!(settings.validate().is_err());
    }
}
