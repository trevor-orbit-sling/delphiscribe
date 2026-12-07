use std::time::Duration;

use anyhow::Result;
use tokio::time::timeout;
use zbus::{Connection, Proxy, fdo};

use crate::{service, settings::Settings};

const CHECK_TIMEOUT: Duration = Duration::from_secs(2);

pub struct Running {
    pub hold: String,
    // An empty value means disabled. An absent value means the daemon did not report it.
    pub toggle: Option<String>,
    pub peripheral: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Agreement {
    Matches,
    Differs,
    Unverified,
}

impl Running {
    pub fn compare(&self, saved: &Settings) -> Agreement {
        if self.hold != saved.hotkey
            || self
                .toggle
                .as_deref()
                .is_some_and(|key| key != saved.toggle_hotkey.as_deref().unwrap_or_default())
            || self
                .peripheral
                .as_deref()
                .is_some_and(|key| key != saved.peripheral_hotkey.as_deref().unwrap_or_default())
        {
            Agreement::Differs
        } else if self.toggle.is_none()
            || (saved.peripheral_hotkey.is_some() && self.peripheral.is_none())
        {
            Agreement::Unverified
        } else {
            Agreement::Matches
        }
    }

    pub fn summary(&self) -> String {
        summary(
            &self.hold,
            self.toggle.as_deref(),
            self.peripheral.as_deref(),
        )
    }
}

pub fn summary(hold: &str, toggle: Option<&str>, peripheral: Option<&str>) -> String {
    let toggle = match toggle {
        Some("") => "Disabled".into(),
        Some(key) => label(key),
        None => "Unverified".into(),
    };
    let mut result = format!("Hold {} · Start/stop {toggle}", label(hold));
    if let Some(key) = peripheral.filter(|key| !key.is_empty()) {
        result.push_str(&format!(" · Peripheral {}", label(key)));
    }
    result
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
        let (hold, toggle, peripheral) = tokio::join!(
            daemon.call::<_, _, String>("Config", &()),
            daemon.call::<_, _, String>("ToggleShortcut", &()),
            daemon.call::<_, _, String>("PeripheralShortcut", &()),
        );
        Ok(Some(Running {
            hold: hold?,
            toggle: toggle.ok(),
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
            toggle_hotkey: Some("Scroll_Lock".into()),
            ..Settings::default()
        };
        let mut running = Running {
            hold: "F8".into(),
            toggle: Some(String::new()),
            peripheral: None,
        };
        assert_eq!(running.compare(&saved), Agreement::Differs);
        running.hold = "Pause".into();
        assert_eq!(running.compare(&saved), Agreement::Differs);
        running.toggle = None;
        assert_eq!(running.compare(&saved), Agreement::Unverified);
        running.toggle = Some("Scroll_Lock".into());
        assert_eq!(running.compare(&saved), Agreement::Matches);
        assert_eq!(running.summary(), "Hold Pause · Start/stop Scroll Lock");
        running.hold = "F8".into();
        running.toggle = Some(String::new());
        assert_eq!(running.compare(&Settings::default()), Agreement::Matches);

        let saved = Settings {
            peripheral_hotkey: Some("F13".into()),
            ..Settings::default()
        };
        assert_eq!(running.compare(&saved), Agreement::Unverified);
        running.peripheral = Some(String::new());
        assert_eq!(running.compare(&saved), Agreement::Differs);
        running.peripheral = Some("F13".into());
        assert_eq!(running.compare(&saved), Agreement::Matches);
        assert_eq!(
            running.summary(),
            "Hold F8 · Start/stop Disabled · Peripheral F13"
        );
    }
}
