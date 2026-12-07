use std::time::{Duration, Instant};

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    #[default]
    Clean,
    Email,
    Literal,
}

impl Profile {
    pub fn name(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Email => "email",
            Self::Literal => "literal",
        }
    }
}

/// The destination category sent by the Chrome companion. `literal` marks AI
/// assistants and `clean` any other site.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserCategory {
    Clean,
    Email,
    Literal,
    Chat,
}

impl BrowserCategory {
    const ALL: [Self; 4] = [Self::Clean, Self::Email, Self::Literal, Self::Chat];

    pub fn name(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Email => "email",
            Self::Literal => "literal",
            Self::Chat => "chat",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|category| category.name() == name)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserMessage {
    pub profile: BrowserCategory,
    pub token: String,
}

#[derive(Debug)]
pub struct BrowserContext {
    message: BrowserMessage,
    received: Instant,
}

impl BrowserContext {
    pub fn new(message: BrowserMessage) -> anyhow::Result<Self> {
        anyhow::ensure!(
            !message.token.is_empty()
                && message.token.len() <= 36
                && message
                    .token
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
            "invalid browser token"
        );
        Ok(Self {
            message,
            received: Instant::now(),
        })
    }

    pub fn fresh(&self) -> Option<&BrowserMessage> {
        (self.received.elapsed() < Duration::from_secs(45)).then_some(&self.message)
    }

    pub fn is_browser(app: &str) -> bool {
        matches!(
            app.trim_end_matches(".desktop")
                .to_ascii_lowercase()
                .as_str(),
            "google-chrome"
                | "google-chrome-beta"
                | "com.google.chrome"
                | "chromium"
                | "org.chromium.chromium"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chrome_categories_parse_from_the_companion_message() -> anyhow::Result<()> {
        for name in ["clean", "email", "literal", "chat"] {
            let message: BrowserMessage =
                serde_json::from_str(&format!(r#"{{"profile":"{name}","token":"a-1"}}"#))?;
            assert_eq!(message.profile.name(), name);
            assert_eq!(BrowserCategory::parse(name), Some(message.profile));
        }
        assert_eq!(BrowserCategory::parse("terminal"), None);
        Ok(())
    }
}
