use eframe::egui::{self, Key, Modifiers};

use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Target {
    Dictation,
    Edit,
    Peripheral,
}

impl Target {
    pub(super) const ALL: [Self; 3] = [Self::Dictation, Self::Edit, Self::Peripheral];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Dictation => "Dictation key",
            Self::Edit => "Edit key",
            Self::Peripheral => "Peripheral key",
        }
    }

    pub(super) fn key(self, settings: &Settings) -> Option<&str> {
        match self {
            Self::Dictation => Some(&settings.hotkey),
            Self::Edit => settings.edit_hotkey.as_deref(),
            Self::Peripheral => settings.peripheral_hotkey.as_deref(),
        }
    }

    /// Which other DelphiScribe key already uses `value`, if any.
    pub(super) fn taken_by(self, settings: &Settings, value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|other| {
            *other != self
                && other
                    .key(settings)
                    .is_some_and(|key| key.eq_ignore_ascii_case(value))
        })
    }
}

pub(super) struct Capture {
    pub target: Target,
    pub presets: bool,
    pub error: Option<&'static str>,
}

pub(super) fn accelerator(key: Key, modifiers: Modifiers) -> Option<String> {
    let name = key.name();
    let function_key = name.strip_prefix('F').is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    });
    if !(function_key || modifiers.ctrl || modifiers.alt) {
        return None;
    }
    let key = match key {
        Key::Enter => "Return".into(),
        Key::Space => "space".into(),
        Key::Backspace => "BackSpace".into(),
        Key::PageUp => "Page_Up".into(),
        Key::PageDown => "Page_Down".into(),
        Key::ArrowUp
        | Key::ArrowDown
        | Key::ArrowLeft
        | Key::ArrowRight
        | Key::Insert
        | Key::Delete
        | Key::Home
        | Key::End => name.into(),
        _ if function_key => name.into(),
        _ if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() => {
            name.to_ascii_lowercase()
        }
        _ => return None,
    };
    let mut accelerator = String::new();
    for (enabled, name) in [
        (modifiers.ctrl, "<Control>"),
        (modifiers.alt, "<Alt>"),
        (modifiers.shift, "<Shift>"),
    ] {
        if enabled {
            accelerator.push_str(name);
        }
    }
    accelerator.push_str(&key);
    Some(accelerator)
}

pub(super) fn take_key(input: &mut egui::RawInput) -> Option<(Key, Modifiers)> {
    let mut captured = None;
    input.events.retain(|event| match event {
        egui::Event::Key { key: Key::Tab, .. } => true,
        egui::Event::Key {
            key: Key::Enter,
            modifiers,
            ..
        } if modifiers.is_none() => true,
        egui::Event::Key {
            key,
            modifiers,
            pressed,
            repeat,
            ..
        } => {
            if *pressed && !*repeat && captured.is_none() {
                captured = Some((*key, *modifiers));
            }
            false
        }
        egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_) => {
            false
        }
        _ => true,
    });
    captured
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_function_keys_and_modified_letters_without_stealing_typing_keys() {
        assert_eq!(accelerator(Key::F9, Modifiers::NONE).as_deref(), Some("F9"));
        assert!(accelerator(Key::A, Modifiers::NONE).is_none());
        assert!(accelerator(Key::A, Modifiers::SHIFT).is_none());
        let chord = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(
            accelerator(Key::A, chord).as_deref(),
            Some("<Control><Shift>a")
        );
        assert_eq!(crate::shortcuts::label("<Control><Shift>a"), "Ctrl+Shift+a");
    }
}
