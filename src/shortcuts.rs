use std::{
    process::{Command, Stdio},
    time::Duration,
};

use anyhow::Result;
use tokio::time::timeout;
use zbus::{Connection, Proxy, fdo};

use crate::{service, settings::Settings};

const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

pub struct Running {
    pub hold: String,
    // An empty value means disabled. An absent value means the daemon did not report it.
    pub edit: Option<String>,
    pub peripheral: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Agreement {
    Matches,
    Differs,
    Unverified,
}

impl Running {
    /// Compare with saved settings whose edit key has been resolved.
    pub fn compare(&self, saved: &Settings) -> Agreement {
        if self.hold != saved.hotkey
            || self
                .edit
                .as_deref()
                .is_some_and(|key| key != saved.edit_hotkey.as_deref().unwrap_or_default())
            || self
                .peripheral
                .as_deref()
                .is_some_and(|key| key != saved.peripheral_hotkey.as_deref().unwrap_or_default())
        {
            Agreement::Differs
        } else if self.edit.is_none()
            || (saved.peripheral_hotkey.is_some() && self.peripheral.is_none())
        {
            Agreement::Unverified
        } else {
            Agreement::Matches
        }
    }

    pub fn summary(&self) -> String {
        summary(&self.hold, self.edit.as_deref(), self.peripheral.as_deref())
    }
}

pub fn summary(dictation: &str, edit: Option<&str>, peripheral: Option<&str>) -> String {
    let edit = match edit {
        Some("") => "Disabled".into(),
        Some(key) => label(key),
        None => "Unverified".into(),
    };
    let mut result = format!("Dictation {} · Edit {edit}", label(dictation));
    if let Some(key) = peripheral.filter(|key| !key.is_empty()) {
        result.push_str(&format!(" · Peripheral {}", label(key)));
    }
    result
}

/// Dictation key candidates in order of preference. F8 stays first because it
/// is the documented default; the rest are free on most layouts.
pub const DICTATION_CANDIDATES: &[&str] = &["F8", "Pause", "F9", "F10", "F7", "F6", "F12", "F11"];

/// Edit key candidates in order of preference. Scroll Lock and Pause do
/// nothing in most apps. Insert is left out because editors use it to switch
/// to overtype.
pub const EDIT_CANDIDATES: &[&str] = &[
    "Scroll_Lock",
    "Pause",
    "F9",
    "F10",
    "F7",
    "F6",
    "F12",
    "F11",
];

/// Keys the GNOME extension always grabs for its own commands.
const DELPHISCRIBE_KEYS: [(&str, &str); 3] = [
    (
        "<Super><Shift>d",
        "DelphiScribe uses it to open Learned words",
    ),
    (
        "<Super><Shift>c",
        "DelphiScribe uses it to copy the last dictation",
    ),
    ("Escape", "DelphiScribe uses it to cancel a recording"),
];

const GNOME_SCHEMAS: [(&str, &str); 5] = [
    ("org.gnome.desktop.wm.keybindings", "Windows"),
    ("org.gnome.shell.keybindings", "GNOME Shell"),
    ("org.gnome.mutter.keybindings", "Windows"),
    ("org.gnome.mutter.wayland.keybindings", "System"),
    ("org.gnome.settings-daemon.plugins.media-keys", "System"),
];
const CUSTOM_LIST: &str = "custom-keybindings";
const CUSTOM_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";

const CONTROL: u8 = 1;
const ALT: u8 = 2;
const SHIFT: u8 = 4;
const SUPER: u8 = 8;
const HYPER: u8 = 16;

/// An accelerator reduced to comparable parts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accelerator {
    modifiers: u8,
    key: String,
}

impl Accelerator {
    /// Parse a GTK accelerator such as `<Primary><Shift>a` or `Pause`.
    pub fn parse(value: &str) -> Option<Self> {
        let mut rest = value.trim();
        let mut modifiers = 0;
        while let Some(stripped) = rest.strip_prefix('<') {
            let (name, after) = stripped.split_once('>')?;
            modifiers |= match name.to_ascii_lowercase().as_str() {
                "primary" | "control" | "ctrl" | "ctl" => CONTROL,
                "alt" | "mod1" => ALT,
                "shift" => SHIFT,
                "super" | "mod4" | "meta" => SUPER,
                "hyper" => HYPER,
                _ => return None,
            };
            rest = after;
        }
        (!rest.is_empty()).then(|| Self {
            modifiers,
            key: rest.to_ascii_lowercase(),
        })
    }
}

/// A shortcut something else already uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// Who uses it, such as "Windows: Close".
    pub owner: String,
    accelerator: Accelerator,
}

/// What detection and the clash check know about this computer.
#[derive(Clone, Debug, Default)]
pub struct KeyEnvironment {
    bindings: Vec<Binding>,
    /// Keys the attached keyboards report. `None` when unknown, in which case
    /// every key counts as present.
    keyboard: Option<Keyboard>,
}

impl KeyEnvironment {
    /// Read GNOME shortcuts with `gsettings` and the attached keyboards from
    /// `/proc/bus/input/devices`. Missing tools or files leave that part empty.
    pub fn read() -> Self {
        let mut bindings = Vec::new();
        for (schema, area) in GNOME_SCHEMAS {
            let Some(output) = gsettings(&["list-recursively", schema]) else {
                continue;
            };
            for (_, key, value) in parse_gsettings(&output) {
                if key == CUSTOM_LIST {
                    for path in parse_strings(&value) {
                        bindings.extend(custom_binding(&path));
                    }
                } else {
                    bindings.extend(gnome_bindings(area, &key, &value));
                }
            }
        }
        let keyboard = std::fs::read_to_string("/proc/bus/input/devices")
            .ok()
            .and_then(|devices| Keyboard::parse(&devices));
        Self { bindings, keyboard }
    }

    #[cfg(test)]
    pub fn from_parts(bindings: Vec<Binding>, keyboard: Option<Keyboard>) -> Self {
        Self { bindings, keyboard }
    }

    /// Who else uses this key, if anyone.
    pub fn clash(&self, key: &str) -> Option<String> {
        let wanted = Accelerator::parse(key)?;
        DELPHISCRIBE_KEYS
            .iter()
            .find(|(value, _)| Accelerator::parse(value).as_ref() == Some(&wanted))
            .map(|(_, owner)| (*owner).to_owned())
            .or_else(|| {
                self.bindings
                    .iter()
                    .find(|binding| binding.accelerator == wanted)
                    .map(|binding| format!("GNOME uses it for {}", binding.owner))
            })
    }

    /// Whether an attached keyboard has this key.
    pub fn present(&self, key: &str) -> bool {
        let Some(keyboard) = &self.keyboard else {
            return true;
        };
        let Some(accelerator) = Accelerator::parse(key) else {
            return false;
        };
        evdev_code(&accelerator.key).is_none_or(|code| keyboard.has(code))
    }

    /// The first candidate the keyboard has, nothing else uses, and no other
    /// DelphiScribe key takes. Falls back to the first candidate that is only
    /// free of other DelphiScribe keys.
    pub fn detect(&self, candidates: &[&str], taken: &[&str]) -> String {
        let free = |key: &&&str| !taken.iter().any(|other| other.eq_ignore_ascii_case(key));
        candidates
            .iter()
            .filter(free)
            .find(|key| self.present(key) && self.clash(key).is_none())
            .or_else(|| candidates.iter().find(free))
            .map_or_else(|| "F12".into(), |key| (*key).to_owned())
    }
}

fn gsettings(args: &[&str]) -> Option<String> {
    let output = Command::new("gsettings")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

fn custom_binding(path: &str) -> Vec<Binding> {
    if !path.starts_with('/') || !path.ends_with('/') {
        return Vec::new();
    }
    let schema = format!("{CUSTOM_SCHEMA}:{path}");
    gsettings(&["list-recursively", &schema])
        .map_or_else(Vec::new, |output| custom_bindings(&output))
}

/// Bindings from one custom shortcut's `gsettings list-recursively` output.
fn custom_bindings(output: &str) -> Vec<Binding> {
    let entries = parse_gsettings(output);
    let value = |name: &str| {
        entries
            .iter()
            .find(|(_, key, _)| key == name)
            .map(|(_, _, value)| parse_strings(value))
            .unwrap_or_default()
    };
    let owner = match value("name").into_iter().next() {
        Some(name) => format!("the custom shortcut “{name}”"),
        None => "a custom shortcut".to_owned(),
    };
    value("binding")
        .iter()
        .filter_map(|key| Accelerator::parse(key))
        .map(|accelerator| Binding {
            owner: owner.clone(),
            accelerator,
        })
        .collect()
}

fn gnome_bindings(area: &str, key: &str, value: &str) -> Vec<Binding> {
    let mut action = key.replace('-', " ");
    if let Some(first) = action.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    parse_strings(value)
        .iter()
        .filter_map(|accelerator| Accelerator::parse(accelerator))
        .map(|accelerator| Binding {
            owner: format!("{area}: {action}"),
            accelerator,
        })
        .collect()
}

/// Split `gsettings list-recursively` lines into schema, key and value.
fn parse_gsettings(output: &str) -> Vec<(String, String, String)> {
    output
        .lines()
        .filter_map(|line| {
            let (schema, rest) = line.split_once(' ')?;
            let (key, value) = rest.split_once(' ')?;
            Some((schema.into(), key.into(), value.trim().into()))
        })
        .collect()
}

/// The strings in a GVariant text value: `['a', "b's"]`, `'a'` or `@as []`.
fn parse_strings(value: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut characters = value.chars();
    while let Some(quote) = characters.next() {
        if quote != '\'' && quote != '"' {
            continue;
        }
        let mut item = String::new();
        while let Some(next) = characters.next() {
            match next {
                '\\' => item.extend(characters.next()),
                _ if next == quote => break,
                _ => item.push(next),
            }
        }
        if !item.is_empty() {
            result.push(item);
        }
    }
    result
}

/// Linux input event codes for keys that not every keyboard has.
fn evdev_code(key: &str) -> Option<u16> {
    Some(match key {
        "scroll_lock" => 70,
        "pause" | "break" => 119,
        "insert" => 110,
        "print" => 99,
        "f11" => 87,
        "f12" => 88,
        _ => {
            let number: u16 = key.strip_prefix('f')?.parse().ok()?;
            match number {
                1..=10 => 58 + number,
                13..=24 => 170 + number,
                _ => return None,
            }
        }
    })
}

/// Keys reported by the attached full keyboards.
#[derive(Clone, Debug, Default)]
pub struct Keyboard {
    keys: Vec<u64>,
}

impl Keyboard {
    const EV_KEY: u32 = 1;
    const EV_REP: u32 = 20;
    const KEY_A: u16 = 30;

    /// Read `/proc/bus/input/devices`. Only devices that repeat keys and have
    /// an A key count, so mice, power buttons and media remotes are skipped.
    pub fn parse(devices: &str) -> Option<Self> {
        let mut keys: Vec<u64> = Vec::new();
        let mut found = false;
        for block in devices.split("\n\n") {
            let bitmap = |name: &str| {
                let prefix = format!("B: {name}=");
                block
                    .lines()
                    .find_map(|line| line.strip_prefix(prefix.as_str()))
                    .map(|value| {
                        value
                            .split_whitespace()
                            .rev()
                            .map(|word| u64::from_str_radix(word, 16).unwrap_or(0))
                            .collect::<Vec<_>>()
                    })
            };
            let (Some(events), Some(device)) = (bitmap("EV"), bitmap("KEY")) else {
                continue;
            };
            let device = Self { keys: device };
            let has_event = |bit: u32| events.first().is_some_and(|word| word & (1 << bit) != 0);
            if !has_event(Self::EV_KEY) || !has_event(Self::EV_REP) || !device.has(Self::KEY_A) {
                continue;
            }
            found = true;
            if keys.len() < device.keys.len() {
                keys.resize(device.keys.len(), 0);
            }
            for (into, word) in keys.iter_mut().zip(device.keys) {
                *into |= word;
            }
        }
        found.then_some(Self { keys })
    }

    fn has(&self, code: u16) -> bool {
        self.keys
            .get(usize::from(code / 64))
            .is_some_and(|word| word & (1 << (code % 64)) != 0)
    }
}

pub fn label(key: &str) -> String {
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

pub async fn read(connection: &Connection) -> Result<Option<Running>> {
    Ok(timeout(CHECK_TIMEOUT, async {
        let bus = fdo::DBusProxy::new(connection).await?;
        let owner = match bus.get_name_owner(service::NAME.try_into()?).await {
            Ok(owner) => owner,
            Err(fdo::Error::NameHasNoOwner(_)) => return Ok(None),
            Err(error) => return Err(zbus::Error::from(error)),
        };
        // Pin all reads to one daemon instance, even if it restarts during the check.
        let daemon = Proxy::new(connection, owner, service::PATH, service::NAME).await?;
        let (hold, edit, peripheral) = tokio::join!(
            daemon.call::<_, _, String>("Config", &()),
            daemon.call::<_, _, String>("EditShortcut", &()),
            daemon.call::<_, _, String>("PeripheralShortcut", &()),
        );
        Ok(Some(Running {
            hold: hold?,
            edit: edit.ok(),
            peripheral: peripheral.ok(),
        }))
    })
    .await??)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_saved_shortcuts_from_running_values() {
        let saved = Settings {
            hotkey: "Pause".into(),
            edit_hotkey: Some("Scroll_Lock".into()),
            ..Settings::default()
        };
        let mut running = Running {
            hold: "F8".into(),
            edit: Some(String::new()),
            peripheral: None,
        };
        assert_eq!(running.compare(&saved), Agreement::Differs);
        running.hold = "Pause".into();
        assert_eq!(running.compare(&saved), Agreement::Differs);
        running.edit = None;
        assert_eq!(running.compare(&saved), Agreement::Unverified);
        running.edit = Some("Scroll_Lock".into());
        assert_eq!(running.compare(&saved), Agreement::Matches);
        assert_eq!(running.summary(), "Dictation Pause · Edit Scroll Lock");

        let saved = Settings {
            edit_hotkey: Some("F9".into()),
            peripheral_hotkey: Some("F13".into()),
            ..Settings::default()
        };
        running.hold = "F8".into();
        running.edit = Some("F9".into());
        assert_eq!(running.compare(&saved), Agreement::Unverified);
        running.peripheral = Some(String::new());
        assert_eq!(running.compare(&saved), Agreement::Differs);
        running.peripheral = Some("F13".into());
        assert_eq!(running.compare(&saved), Agreement::Matches);
        assert_eq!(running.summary(), "Dictation F8 · Edit F9 · Peripheral F13");
    }

    const SAMPLE: &str = "\
org.gnome.desktop.wm.keybindings close ['<Alt>F4', '<Super>q']
org.gnome.desktop.wm.keybindings begin-resize ['<Alt>F8']
org.gnome.desktop.wm.keybindings switch-to-workspace-1 ['<Super>Home']
org.gnome.desktop.wm.keybindings minimize @as []
org.gnome.settings-daemon.plugins.media-keys screensaver ['<Super>l']
org.gnome.settings-daemon.plugins.media-keys battery-status ['']
org.gnome.settings-daemon.plugins.media-keys calculator-static ['XF86Calculator']
org.gnome.settings-daemon.plugins.media-keys screenreader '<Alt><Super>s'
org.gnome.mutter.wayland.keybindings switch-to-session-1 ['<Primary><Alt>F1']
";

    fn sample_environment(keyboard: Option<Keyboard>) -> KeyEnvironment {
        let mut bindings: Vec<Binding> = parse_gsettings(SAMPLE)
            .into_iter()
            .flat_map(|(_, key, value)| gnome_bindings("Windows", &key, &value))
            .collect();
        bindings.extend(custom_bindings(
            "\
org.gnome.settings-daemon.plugins.media-keys.custom-keybinding binding 'Pause'
org.gnome.settings-daemon.plugins.media-keys.custom-keybinding command 'flameshot gui'
org.gnome.settings-daemon.plugins.media-keys.custom-keybinding name 'Screenshot tool'
",
        ));
        KeyEnvironment::from_parts(bindings, keyboard)
    }

    #[test]
    fn reads_gnome_keybinding_values() {
        assert_eq!(
            parse_strings("['<Alt>F4', '<Super>q']"),
            ["<Alt>F4", "<Super>q"]
        );
        assert!(parse_strings("@as []").is_empty());
        assert!(parse_strings("['']").is_empty());
        assert_eq!(parse_strings("'<Alt><Super>s'"), ["<Alt><Super>s"]);
        assert_eq!(parse_strings(r#"["it's"]"#), ["it's"]);
        assert_eq!(
            Accelerator::parse("<Primary><Shift>A"),
            Accelerator::parse("<Shift><Control>a")
        );
        assert_ne!(Accelerator::parse("<Super>l"), Accelerator::parse("l"));
        assert_eq!(Accelerator::parse("<Bogus>a"), None);
    }

    #[test]
    fn finds_clashes_with_gnome_and_delphiscribe_shortcuts() {
        let environment = sample_environment(None);
        assert_eq!(
            environment.clash("<Alt>F4").as_deref(),
            Some("GNOME uses it for Windows: Close")
        );
        assert_eq!(
            environment.clash("<Control><Alt>F1").as_deref(),
            Some("GNOME uses it for Windows: Switch to session 1")
        );
        assert_eq!(
            environment.clash("<Super><Alt>S").as_deref(),
            Some("GNOME uses it for Windows: Screenreader")
        );
        assert_eq!(
            environment.clash("Pause").as_deref(),
            Some("GNOME uses it for the custom shortcut “Screenshot tool”")
        );
        assert_eq!(
            environment.clash("<Super><Shift>D").as_deref(),
            Some("DelphiScribe uses it to open Learned words")
        );
        for free in ["F8", "Scroll_Lock", "<Alt>F5", "<Super>m"] {
            assert_eq!(environment.clash(free), None, "{free}");
        }
    }

    // A full-size keyboard, then a laptop keyboard without Pause or Scroll Lock.
    const DEVICES: &str = "\
I: Bus=0003 Vendor=046d Product=c52b Version=0111
N: Name=\"Logitech USB Receiver\"
H: Handlers=sysrq kbd leds event2
B: EV=120013
B: KEY=1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe

I: Bus=0003 Vendor=046d Product=c52b Version=0111
N: Name=\"Logitech USB Receiver Mouse\"
B: EV=17
B: KEY=ffff0000 0 0 0 0
";

    fn laptop() -> Keyboard {
        // Bits 1–68 (Escape to F10) plus F11 and F12, without Scroll Lock (70)
        // or Pause (119).
        let mut low: u64 = 0;
        for code in 1..64 {
            low |= 1 << code;
        }
        let mut high: u64 = 0;
        for code in [64, 65, 66, 67, 68, 87, 88] {
            high |= 1 << (code - 64);
        }
        Keyboard {
            keys: vec![low, high],
        }
    }

    #[test]
    fn reads_which_keys_the_keyboards_have() {
        let keyboard = Keyboard::parse(DEVICES).expect("a keyboard");
        let environment = KeyEnvironment::from_parts(Vec::new(), Some(keyboard));
        for key in ["Pause", "Scroll_Lock", "F9", "<Control>a"] {
            assert!(environment.present(key), "{key}");
        }
        let environment = KeyEnvironment::from_parts(Vec::new(), Some(laptop()));
        assert!(!environment.present("Pause"));
        assert!(!environment.present("Scroll_Lock"));
        assert!(environment.present("F9"));
        assert!(KeyEnvironment::default().present("Scroll_Lock"));
        assert!(
            Keyboard::parse("N: Name=\"Power Button\"\nB: EV=3\nB: KEY=10000000000000 0\n")
                .is_none()
        );
    }

    #[test]
    fn detects_free_keys_that_exist() {
        let full = KeyEnvironment::from_parts(Vec::new(), Keyboard::parse(DEVICES));
        assert_eq!(full.detect(EDIT_CANDIDATES, &["F8"]), "Scroll_Lock");
        assert_eq!(full.detect(EDIT_CANDIDATES, &["Scroll_Lock"]), "Pause");
        assert_eq!(full.detect(DICTATION_CANDIDATES, &[]), "F8");

        let laptop = KeyEnvironment::from_parts(Vec::new(), Some(laptop()));
        assert_eq!(laptop.detect(EDIT_CANDIDATES, &["F8"]), "F9");
        assert_eq!(laptop.detect(EDIT_CANDIDATES, &["f9", "F8"]), "F10");

        // Pause belongs to a custom GNOME shortcut and Scroll Lock is missing.
        let mut without_scroll = Keyboard::parse(DEVICES).unwrap();
        without_scroll.keys[1] &= !(1 << (70 - 64));
        let busy = sample_environment(Some(without_scroll));
        assert_eq!(busy.detect(EDIT_CANDIDATES, &["F8"]), "F9");

        // Nothing is free: the first candidate no other DelphiScribe key uses.
        let mut everything = Vec::new();
        for key in EDIT_CANDIDATES {
            everything.extend(gnome_bindings("Windows", "busy", &format!("['{key}']")));
        }
        let crowded = KeyEnvironment::from_parts(everything, None);
        assert_eq!(crowded.detect(EDIT_CANDIDATES, &["Scroll_Lock"]), "Pause");
    }
}
