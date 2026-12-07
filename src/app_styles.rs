//! Destination groups and the output style each one uses.

use serde::{Deserialize, Serialize};

use crate::profile::{BrowserCategory, Profile};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Destination {
    Email,
    Chat,
    Assistant,
    Terminal,
    Code,
    Other,
}

impl Destination {
    pub const ALL: [Self; 6] = [
        Self::Email,
        Self::Chat,
        Self::Assistant,
        Self::Terminal,
        Self::Code,
        Self::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Email => "Email",
            Self::Chat => "Chat",
            Self::Assistant => "AI assistants",
            Self::Terminal => "Terminals",
            Self::Code => "Code editors",
            Self::Other => "Everything else",
        }
    }

    pub fn examples(self) -> &'static str {
        match self {
            Self::Email => "Gmail, Outlook on the web, Thunderbird, Evolution",
            Self::Chat => "Slack, Discord, Teams, Telegram, Signal, Element",
            Self::Assistant => "ChatGPT and Claude in Chrome",
            Self::Terminal => "Terminal, Console, Ptyxis, Ghostty, Kitty, Konsole",
            Self::Code => "VS Code, VSCodium, Zed",
            Self::Other => "Other apps and websites",
        }
    }

    /// The style used when neither this group nor Output style is set.
    pub fn built_in(self) -> Profile {
        match self {
            Self::Email => Profile::Email,
            Self::Chat | Self::Other => Profile::Clean,
            Self::Assistant | Self::Terminal | Self::Code => Profile::Literal,
        }
    }

    pub fn for_browser(category: BrowserCategory) -> Self {
        match category {
            BrowserCategory::Email => Self::Email,
            BrowserCategory::Chat => Self::Chat,
            BrowserCategory::Literal => Self::Assistant,
            BrowserCategory::Clean => Self::Other,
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
            | "benchy" => Self::Terminal,
            "dev.zed.zed"
            | "zed"
            | "code"
            | "code-oss"
            | "com.visualstudio.code"
            | "codium"
            | "com.vscodium.codium" => Self::Code,
            "org.gnome.evolution"
            | "org.mozilla.thunderbird"
            | "thunderbird"
            | "eu.betterbird.betterbird" => Self::Email,
            "slack"
            | "com.slack.slack"
            | "discord"
            | "com.discordapp.discord"
            | "dev.vencord.vesktop"
            | "vesktop"
            | "teams-for-linux"
            | "com.github.isomorphicdude.teams-for-linux"
            | "org.telegram.desktop"
            | "telegramdesktop"
            | "signal"
            | "org.signal.signal"
            | "signal-desktop"
            | "im.riot.riot"
            | "element"
            | "element-desktop" => Self::Chat,
            _ => Self::Other,
        }
    }
}

/// A chosen style for each destination group. `None` follows Output style,
/// then the group's built-in style.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct AppStyles {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<Profile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chat: Option<Profile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assistant: Option<Profile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub terminal: Option<Profile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<Profile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<Profile>,
}

impl AppStyles {
    pub fn get(&self, destination: Destination) -> Option<Profile> {
        *self.slot(destination)
    }

    pub fn get_mut(&mut self, destination: Destination) -> &mut Option<Profile> {
        match destination {
            Destination::Email => &mut self.email,
            Destination::Chat => &mut self.chat,
            Destination::Assistant => &mut self.assistant,
            Destination::Terminal => &mut self.terminal,
            Destination::Code => &mut self.code,
            Destination::Other => &mut self.other,
        }
    }

    fn slot(&self, destination: Destination) -> &Option<Profile> {
        match destination {
            Destination::Email => &self.email,
            Destination::Chat => &self.chat,
            Destination::Assistant => &self.assistant,
            Destination::Terminal => &self.terminal,
            Destination::Code => &self.code,
            Destination::Other => &self.other,
        }
    }

    /// A group's own choice wins, then Output style, then the built-in style.
    pub fn resolve(&self, output_style: Option<Profile>, destination: Destination) -> Profile {
        self.get(destination)
            .or(output_style)
            .unwrap_or_else(|| destination.built_in())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_and_sites_fall_into_destination_groups() {
        for (app, destination) in [
            ("org.gnome.Ptyxis.desktop", Destination::Terminal),
            ("com.mitchellh.ghostty", Destination::Terminal),
            ("kitty", Destination::Terminal),
            ("code.desktop", Destination::Code),
            ("dev.zed.Zed.desktop", Destination::Code),
            ("org.mozilla.Thunderbird.desktop", Destination::Email),
            ("com.slack.Slack.desktop", Destination::Chat),
            ("discord", Destination::Chat),
            ("org.gnome.TextEditor.desktop", Destination::Other),
            ("", Destination::Other),
        ] {
            assert_eq!(Destination::for_app(app), destination, "{app}");
        }
        assert_eq!(
            Destination::for_browser(BrowserCategory::Email),
            Destination::Email
        );
        assert_eq!(
            Destination::for_browser(BrowserCategory::Chat),
            Destination::Chat
        );
        assert_eq!(
            Destination::for_browser(BrowserCategory::Literal),
            Destination::Assistant
        );
        assert_eq!(
            Destination::for_browser(BrowserCategory::Clean),
            Destination::Other
        );
    }

    #[test]
    fn built_in_styles_keep_terminals_literal_and_email_formal() {
        let styles = AppStyles::default();
        let resolve = |destination| styles.resolve(None, destination);
        assert_eq!(resolve(Destination::Terminal), Profile::Literal);
        assert_eq!(resolve(Destination::Code), Profile::Literal);
        assert_eq!(resolve(Destination::Assistant), Profile::Literal);
        assert_eq!(resolve(Destination::Email), Profile::Email);
        assert_eq!(resolve(Destination::Chat), Profile::Clean);
        assert_eq!(resolve(Destination::Other), Profile::Clean);
    }

    #[test]
    fn a_group_choice_beats_output_style_which_beats_the_built_in_style() {
        let styles = AppStyles {
            terminal: Some(Profile::Literal),
            chat: Some(Profile::Literal),
            email: Some(Profile::Clean),
            ..AppStyles::default()
        };
        assert_eq!(styles.resolve(None, Destination::Email), Profile::Clean);
        assert_eq!(styles.resolve(None, Destination::Chat), Profile::Literal);
        assert_eq!(styles.resolve(None, Destination::Other), Profile::Clean);
        // Output style still sets every group left on Automatic.
        let everywhere = Some(Profile::Email);
        assert_eq!(
            styles.resolve(everywhere, Destination::Terminal),
            Profile::Literal
        );
        assert_eq!(
            styles.resolve(everywhere, Destination::Code),
            Profile::Email
        );
        assert_eq!(
            styles.resolve(everywhere, Destination::Other),
            Profile::Email
        );
    }

    #[test]
    fn styles_serialize_only_chosen_groups() -> anyhow::Result<()> {
        let styles = AppStyles {
            chat: Some(Profile::Literal),
            ..AppStyles::default()
        };
        assert_eq!(serde_json::to_string(&styles)?, r#"{"chat":"literal"}"#);
        assert_eq!(
            serde_json::from_str::<AppStyles>("{}")?,
            AppStyles::default()
        );
        let mut edited = AppStyles::default();
        *edited.get_mut(Destination::Chat) = Some(Profile::Literal);
        assert_eq!(edited, styles);
        Ok(())
    }
}
