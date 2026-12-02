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

    pub fn for_app(app: &str) -> Self {
        match app
            .trim_end_matches(".desktop")
            .to_ascii_lowercase()
            .as_str()
        {
            "org.gnome.terminal"
            | "gnome-terminal"
            | "gnome-terminal-server"
            | "org.gnome.ptyxis"
            | "ptyxis"
            | "org.gnome.console"
            | "kgx"
            | "com.mitchellh.ghostty"
            | "ghostty"
            | "kitty"
            | "alacritty"
            | "org.wezfurlong.wezterm"
            | "wezterm"
            | "foot"
            | "org.kde.konsole"
            | "konsole"
            | "xfce4-terminal"
            | "dev.zed.zed"
            | "code"
            | "codium"
            | "benchy" => Self::Literal,
            "org.gnome.evolution"
            | "org.mozilla.thunderbird"
            | "thunderbird"
            | "eu.betterbird.betterbird" => Self::Email,
            _ => Self::Clean,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserMessage {
    pub profile: Profile,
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
