use eframe::egui::{self, Key, Modifiers};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Hold,
    Toggle,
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

pub(super) fn label(key: &str) -> String {
    key.replace("<Primary>", "Ctrl+")
        .replace("<Ctrl>", "Ctrl+")
        .replace("<Control>", "Ctrl+")
        .replace("<Alt>", "Alt+")
        .replace("<Shift>", "Shift+")
        .replace("<Super>", "Super+")
        .replace("Scroll_Lock", "Scroll Lock")
        .replace("Page_Up", "Page Up")
        .replace("Page_Down", "Page Down")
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
        assert_eq!(label("<Control><Shift>a"), "Ctrl+Shift+a");
    }
}
