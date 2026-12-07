use std::{
    collections::HashSet,
    env, fs, io,
    os::unix::fs::FileTypeExt,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;
use tokio::{process::Command, time::timeout};
use zbus::{
    Connection, Proxy,
    proxy::{Builder, CacheProperties, MethodFlags},
    zvariant::OwnedValue,
};

use crate::{
    service,
    settings::Settings,
    shortcuts::{self, Agreement},
};

const CHECK_BUDGET: Duration = Duration::from_secs(2);
const GNOME_SHELL: &str = "org.gnome.Shell";
const EXTENSION: &str = "delphiscribe@delphiscribe.local";
const PORTAL: &str = "org.freedesktop.portal.Desktop";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DisplayServer {
    Wayland,
    X11,
    Headless,
}

impl DisplayServer {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "wayland" => Some(Self::Wayland),
            "x11" => Some(Self::X11),
            "tty" | "mir" | "unspecified" => Some(Self::Headless),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Wayland => "Wayland",
            Self::X11 => "X11",
            Self::Headless => "no Wayland or X11 session",
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
enum Desktop {
    Gnome,
    Plasma,
    Sway,
    Hyprland,
    Cosmic,
    Other(String),
    Unknown,
}

impl Desktop {
    fn parse(value: &str) -> Self {
        let mut fallback = Self::Unknown;
        for name in value
            .split(':')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            match name.to_ascii_lowercase().as_str() {
                "gnome" | "gnome-classic" | "gnome-wayland" | "gnome-xorg" => return Self::Gnome,
                "kde" | "plasma" | "plasmawayland" | "plasmax11" => return Self::Plasma,
                "sway" => return Self::Sway,
                "hyprland" => return Self::Hyprland,
                "cosmic" => return Self::Cosmic,
                _ if fallback == Self::Unknown => fallback = Self::Other(name.into()),
                _ => {}
            }
        }
        fallback
    }

    fn label(&self) -> &str {
        match self {
            Self::Gnome => "GNOME",
            Self::Plasma => "KDE Plasma",
            Self::Sway => "Sway",
            Self::Hyprland => "Hyprland",
            Self::Cosmic => "COSMIC",
            Self::Other(name) => name,
            Self::Unknown => "Unknown desktop",
        }
    }
}

#[derive(Default)]
struct SessionHints {
    session_type: String,
    desktop: String,
    wayland_display: bool,
    x11_display: bool,
    sway_socket: bool,
    hyprland_socket: bool,
    remote_shell: bool,
}

fn env_value(key: &str) -> Option<String> {
    env::var(key).ok().filter(|value| !value.is_empty())
}

fn is_socket(path: impl AsRef<Path>) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.file_type().is_socket())
}

impl SessionHints {
    fn from_env() -> Self {
        let hyprland_socket = env_value("XDG_RUNTIME_DIR")
            .zip(env_value("HYPRLAND_INSTANCE_SIGNATURE"))
            .is_some_and(|(runtime, signature)| {
                signature
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                    && is_socket(
                        PathBuf::from(runtime)
                            .join("hypr")
                            .join(signature)
                            .join(".socket.sock"),
                    )
            });
        Self {
            session_type: env_value("XDG_SESSION_TYPE").unwrap_or_default(),
            desktop: env_value("XDG_CURRENT_DESKTOP")
                .or_else(|| env_value("XDG_SESSION_DESKTOP"))
                .or_else(|| env_value("DESKTOP_SESSION"))
                .unwrap_or_default(),
            wayland_display: env_value("WAYLAND_DISPLAY").is_some()
                || env_value("WAYLAND_SOCKET").is_some(),
            x11_display: env_value("DISPLAY").is_some(),
            sway_socket: env_value("SWAYSOCK").is_some_and(is_socket),
            hyprland_socket,
            remote_shell: env_value("SSH_CONNECTION").is_some() || env_value("SSH_TTY").is_some(),
        }
    }

    fn declared_display_server(&self) -> Option<DisplayServer> {
        DisplayServer::parse(&self.session_type)
            .or(self.wayland_display.then_some(DisplayServer::Wayland))
    }

    fn detect(
        &self,
        logged_session: Option<&LogindSession>,
        gnome_bus: bool,
    ) -> (DisplayServer, Desktop) {
        let logged_session = logged_session.filter(|_| !self.remote_shell);
        let server = self
            .declared_display_server()
            .or_else(|| logged_session.and_then(|session| DisplayServer::parse(&session.kind)))
            .or(self.x11_display.then_some(DisplayServer::X11))
            .unwrap_or(DisplayServer::Headless);
        let desktop = Desktop::parse(&self.desktop);
        let desktop = match desktop {
            Desktop::Unknown | Desktop::Other(_) if self.sway_socket => Desktop::Sway,
            Desktop::Unknown | Desktop::Other(_) if self.hyprland_socket => Desktop::Hyprland,
            Desktop::Unknown => {
                let fallback = logged_session
                    .map(|session| Desktop::parse(&session.desktop))
                    .unwrap_or(Desktop::Unknown);
                if fallback == Desktop::Unknown && gnome_bus && server != DisplayServer::Headless {
                    Desktop::Gnome
                } else {
                    fallback
                }
            }
            known => known,
        };
        (server, desktop)
    }
}

#[derive(Default)]
struct LogindSession {
    kind: String,
    desktop: String,
}

async fn graphical_session(hints: &SessionHints) -> Option<LogindSession> {
    if hints.remote_shell
        || hints.declared_display_server().is_some()
            && Desktop::parse(&hints.desktop) != Desktop::Unknown
    {
        return None;
    }
    let session_id = match env_value("XDG_SESSION_ID") {
        Some(value) => value,
        None => {
            let user = env_value("USER").or_else(|| env_value("LOGNAME"))?;
            command(
                "loginctl",
                &["show-user", &user, "-p", "Display", "--value"],
            )
            .await
            .text()?
            .trim()
            .to_owned()
        }
    };
    if session_id.is_empty() {
        return None;
    }
    let output = command(
        "loginctl",
        &["show-session", &session_id, "-p", "Type", "-p", "Desktop"],
    )
    .await;
    let mut session = LogindSession::default();
    for line in output.text()?.lines() {
        if let Some(value) = line.strip_prefix("Type=") {
            session.kind = value.into();
        }
        if let Some(value) = line.strip_prefix("Desktop=") {
            session.desktop = value.into();
        }
    }
    Some(session)
}

fn os() -> String {
    fs::read_to_string("/etc/os-release")
        .or_else(|_| fs::read_to_string("/usr/lib/os-release"))
        .ok()
        .and_then(|release| {
            release.lines().find_map(|line| {
                line.strip_prefix("PRETTY_NAME=")
                    .map(|name| name.trim_matches(['"', '\'']).to_owned())
            })
        })
        .unwrap_or_else(|| env::consts::OS.into())
}

enum Probe {
    Output(Vec<u8>),
    Missing,
    Failed,
    TimedOut,
}

impl Probe {
    fn bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Output(bytes) => Some(bytes),
            _ => None,
        }
    }

    fn text(&self) -> Option<&str> {
        std::str::from_utf8(self.bytes()?).ok()
    }

    fn passed(&self) -> bool {
        matches!(self, Self::Output(_))
    }
}

async fn command(program: &str, args: &[&str]) -> Probe {
    let mut process = Command::new(program);
    process.args(args).env("LC_ALL", "C").kill_on_drop(true);
    if program == "wayland-info" {
        // An inherited WAYLAND_SOCKET can belong to an existing client.
        process.env_remove("WAYLAND_SOCKET");
    }
    match timeout(CHECK_BUDGET, process.output()).await {
        Ok(Ok(output)) if output.status.success() => Probe::Output(output.stdout),
        Ok(Err(error)) if error.kind() == io::ErrorKind::NotFound => Probe::Missing,
        Err(_) => Probe::TimedOut,
        _ => Probe::Failed,
    }
}

struct SessionBus {
    connection: Connection,
    names: HashSet<String>,
}

impl SessionBus {
    fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    async fn open() -> Option<Self> {
        async fn connect() -> zbus::Result<SessionBus> {
            let connection = Connection::session().await?;
            let names = zbus::fdo::DBusProxy::new(&connection)
                .await?
                .list_names()
                .await?
                .into_iter()
                .map(|name| name.as_str().into())
                .collect();
            Ok(SessionBus { connection, names })
        }
        timeout(CHECK_BUDGET, connect()).await.ok()?.ok()
    }

    async fn portal_property(&self, interface: &str, property: &str) -> Option<u32> {
        async fn get(connection: &Connection, interface: &str, property: &str) -> Option<u32> {
            let proxy: Proxy<'_> = Builder::new(connection)
                .destination(PORTAL)
                .ok()?
                .path("/org/freedesktop/portal/desktop")
                .ok()?
                .interface("org.freedesktop.DBus.Properties")
                .ok()?
                .cache_properties(CacheProperties::No)
                .build()
                .await
                .ok()?;
            let value: OwnedValue = proxy
                .call_with_flags(
                    "Get",
                    MethodFlags::NoAutoStart.into(),
                    &(interface, property),
                )
                .await
                .ok()??;
            u32::try_from(value).ok()
        }

        timeout(CHECK_BUDGET, get(&self.connection, interface, property))
            .await
            .ok()?
    }
}

async fn report_portals(bus: &SessionBus) {
    if !bus.has(PORTAL) {
        println!("Desktop portals Unavailable on this session bus.");
        return;
    }
    let (shortcuts, devices) = tokio::join!(
        bus.portal_property("org.freedesktop.portal.GlobalShortcuts", "version"),
        bus.portal_property(
            "org.freedesktop.portal.RemoteDesktop",
            "AvailableDeviceTypes"
        ),
    );
    if let Some(version) = shortcuts {
        println!("Portal shortcut GlobalShortcuts v{version} advertised.");
    } else {
        println!("Portal shortcut GlobalShortcuts unavailable.");
    }
    println!(
        "Portal keyboard {}",
        match devices {
            Some(flags) if flags & 1 != 0 =>
                "RemoteDesktop advertises keyboard support. Input permission is a separate check.",
            Some(_) => "RemoteDesktop keyboard capability absent.",
            None => "RemoteDesktop keyboard capability unavailable.",
        }
    );
}

#[derive(Default, Debug, Eq, PartialEq)]
struct WaylandCapabilities {
    virtual_keyboard: bool,
    layer_shell: bool,
    window_list: bool,
}

impl WaylandCapabilities {
    fn parse(output: &str) -> Self {
        let mut capabilities = Self::default();
        for line in output.lines() {
            let Some(global) = line
                .trim_start()
                .strip_prefix("interface: '")
                .and_then(|value| value.split('\'').next())
            else {
                continue;
            };
            match global {
                "zwp_virtual_keyboard_manager_v1" => capabilities.virtual_keyboard = true,
                "zwlr_layer_shell_v1" => capabilities.layer_shell = true,
                "ext_foreign_toplevel_list_v1"
                | "zwlr_foreign_toplevel_manager_v1"
                | "zcosmic_toplevel_info_v1"
                | "org_kde_plasma_window_management" => capabilities.window_list = true,
                _ => {}
            }
        }
        capabilities
    }
}

async fn report_wayland(desktop: &Desktop) {
    let (registry, compositor) = tokio::join!(command("wayland-info", &[]), async {
        match desktop {
            Desktop::Sway => Some(command("swaymsg", &["-r", "-t", "get_version"]).await),
            Desktop::Hyprland => Some(command("hyprctl", &["-j", "version"]).await),
            _ => None,
        }
    });
    match registry {
        Probe::Missing => println!(
            "Wayland globals To check advertised protocols, install wayland-info (wayland-utils)."
        ),
        Probe::Failed | Probe::TimedOut => {
            println!("Wayland globals The display registry did not respond.")
        }
        Probe::Output(_) => {
            let capabilities = WaylandCapabilities::parse(registry.text().unwrap_or_default());
            let advertised = |present| if present { "advertised" } else { "absent" };
            println!(
                "Wayland globals Virtual keyboard {}, layer shell {}, toplevel list {}.",
                advertised(capabilities.virtual_keyboard),
                advertised(capabilities.layer_shell),
                advertised(capabilities.window_list),
            );
        }
    }
    if let Some(probe) = compositor {
        println!(
            "Compositor IPC  {}",
            match probe {
                Probe::Output(_) => "Version query succeeded.",
                Probe::Missing => "Install the compositor's command-line client to check its IPC.",
                Probe::Failed | Probe::TimedOut => "Version query did not succeed.",
            }
        );
    }
}

#[derive(Deserialize)]
struct PulseInfo {
    server_name: String,
    default_source_name: Option<String>,
}

impl PulseInfo {
    fn from_text(output: &str) -> Option<Self> {
        let key = |name: &str| {
            output.lines().find_map(|line| {
                let (label, value) = line.split_once(':')?;
                (label == name && !value.trim().is_empty()).then(|| value.trim().to_owned())
            })
        };
        Some(Self {
            server_name: key("Server Name")?,
            default_source_name: key("Default Source"),
        })
    }
}

#[derive(Deserialize)]
struct PulseSource {
    name: String,
    description: Option<String>,
    mute: Option<bool>,
    monitor_source: Option<String>,
}

impl PulseSource {
    fn is_monitor(&self) -> bool {
        self.name.ends_with(".monitor")
            || self
                .monitor_source
                .as_deref()
                .is_some_and(|value| !value.is_empty() && value != "n/a")
    }

    fn label(&self) -> &str {
        self.description
            .as_deref()
            .filter(|text| !text.is_empty())
            .unwrap_or(&self.name)
    }
}

async fn pulse_info() -> (Option<PulseInfo>, Probe) {
    let probe = command("pactl", &["--format=json", "info"]).await;
    let info = probe
        .bytes()
        .and_then(|data| serde_json::from_slice(data).ok());
    if info.is_some() || matches!(probe, Probe::Missing | Probe::TimedOut) {
        return (info, probe);
    }
    // Older PulseAudio utilities report the same information as plain text.
    let legacy = command("pactl", &["info"]).await;
    (legacy.text().and_then(PulseInfo::from_text), legacy)
}

async fn pulse_sources() -> Option<Vec<PulseSource>> {
    let probe = command("pactl", &["--format=json", "list", "sources"]).await;
    if let Some(sources) = probe
        .bytes()
        .and_then(|data| serde_json::from_slice(data).ok())
    {
        return Some(sources);
    }
    if matches!(probe, Probe::Missing | Probe::TimedOut) {
        return None;
    }
    Some(
        command("pactl", &["list", "short", "sources"])
            .await
            .text()?
            .lines()
            .filter_map(|line| line.split_ascii_whitespace().nth(1))
            .map(|name| PulseSource {
                name: name.into(),
                description: None,
                mute: None,
                monitor_source: None,
            })
            .collect(),
    )
}

#[derive(Debug, Eq, PartialEq)]
enum InputState<'a> {
    Ready(&'a str),
    Muted(&'a str),
    Monitor(&'a str),
    Missing(&'a str),
    Unverified(&'a str),
    NoDefault,
}

fn check_input<'a>(
    selected: Option<&'a str>,
    default_source: Option<&'a str>,
    sources: Option<&'a [PulseSource]>,
) -> InputState<'a> {
    let Some(name) = selected
        .filter(|name| !name.is_empty() && *name != "@DEFAULT_SOURCE@")
        .or(default_source.filter(|name| !name.is_empty()))
    else {
        return InputState::NoDefault;
    };
    let Some(sources) = sources else {
        return InputState::Unverified(name);
    };
    match sources.iter().find(|source| source.name == name) {
        Some(source) if source.is_monitor() => InputState::Monitor(source.label()),
        Some(source) if source.mute == Some(true) => InputState::Muted(source.label()),
        Some(source) => InputState::Ready(source.label()),
        None => InputState::Missing(name),
    }
}

async fn report_audio() {
    let ((info, pulse), sources, capture, playback) = tokio::join!(
        pulse_info(),
        pulse_sources(),
        command("parec", &["--version"]),
        command("paplay", &["--version"]),
    );
    if !capture.passed() {
        println!(
            "Capture tool    parec unavailable. Install pulseaudio-utils (Fedora or Debian/Ubuntu) or the distro package that supplies parec."
        );
    }
    if !playback.passed() {
        println!("Sound tool      paplay unavailable. Recording cues are unavailable.");
    }

    let Some(info) = info else {
        if matches!(pulse, Probe::Missing) {
            println!(
                "Audio server    Install pactl to verify the PulseAudio-compatible connection."
            );
            return;
        }
        let wireplumber = command("wpctl", &["status"]).await;
        let pipewire = wireplumber.passed() || command("pw-cli", &["info", "0"]).await.passed();
        if pipewire {
            println!(
                "Audio server    Native PipeWire responds. PulseAudio compatibility connection failed."
            );
            println!(
                "                Check pipewire-pulse with systemctl --user status pipewire-pulse.socket pipewire-pulse.service."
            );
        } else {
            println!("Audio server    No reachable PulseAudio-compatible server.");
            println!(
                "                Check your desktop audio services and run pactl info in the graphical session."
            );
        }
        if env_value("PULSE_SERVER").is_some() {
            println!(
                "                PULSE_SERVER overrides the default connection. Check that endpoint too."
            );
        }
        return;
    };

    println!("Audio server    {}", info.server_name);
    let selection = match Settings::load() {
        Ok(settings) => settings.device,
        Err(error) => {
            println!("Settings        {error:#}");
            None
        }
    };
    let selection = env_value("DELPHISCRIBE_DEVICE").or(selection);
    match check_input(
        selection.as_deref(),
        info.default_source_name.as_deref(),
        sources.as_deref(),
    ) {
        InputState::Ready(label) => println!("Microphone      {label}"),
        InputState::Muted(label) => {
            println!("Microphone      {label} is muted. Unmute the input in system sound settings.")
        }
        InputState::Monitor(label) => println!(
            "Microphone      {label} is a playback monitor. Choose a microphone in Settings for dictation."
        ),
        InputState::Missing(name) => {
            println!("Microphone      {name} is unavailable.");
            println!(
                "                Reconnect the microphone or select a connected input in DelphiScribe Settings."
            );
        }
        InputState::Unverified(name) => {
            println!("Microphone      {name} is selected. The source list could not be verified.")
        }
        InputState::NoDefault => println!(
            "Microphone      No default input. Connect a microphone and select it in Settings."
        ),
    }
}

async fn report_adapter(server: DisplayServer, desktop: &Desktop, bus: Option<&SessionBus>) {
    let shell_present = bus.is_some_and(|bus| bus.has(GNOME_SHELL));
    if server == DisplayServer::Wayland && desktop == &Desktop::Gnome && shell_present {
        let result = command("gnome-extensions", &["info", EXTENSION]).await;
        let field = |label| {
            result.text().and_then(|text| {
                text.lines()
                    .find_map(|line| line.trim().strip_prefix(label))
            })
        };
        match field("State: ") {
            Some("ACTIVE") => {
                let loaded = field("Version: ").and_then(|version| version.parse::<u64>().ok());
                let installed = field("Path: ").and_then(installed_extension_version);
                if let Some((loaded, installed)) = loaded.zip(installed).filter(|(a, b)| a != b) {
                    println!(
                        "Desktop adapter GNOME Shell extension v{loaded} active. v{installed} is installed."
                    );
                    println!(
                        "                Reload the extension or sign out and back in to load the update."
                    );
                } else {
                    println!("Desktop adapter GNOME Shell. DelphiScribe extension active.");
                }
            }
            Some(state) => println!(
                "Desktop adapter GNOME Shell extension {state}. Enable {EXTENSION} in Extensions."
            ),
            None if matches!(result, Probe::Missing) => {
                println!(
                    "Desktop adapter GNOME Shell reachable. Install gnome-extensions to verify the extension state."
                );
            }
            None => println!(
                "Desktop adapter GNOME Shell reachable. Install or enable the DelphiScribe extension."
            ),
        }
    } else if server == DisplayServer::Wayland && desktop == &Desktop::Gnome {
        println!("Desktop adapter GNOME Shell is unreachable on this session bus.");
    } else {
        println!("Desktop adapter File transcription only on this session.");
        println!(
            "                Offline file transcription is available with delphiscribe transcribe <file.wav>."
        );
    }
    let daemon = bus.map(|bus| bus.has(service::NAME));
    println!(
        "Daemon          {}",
        match daemon {
            Some(true) => "Running on the session bus.",
            Some(false) if server == DisplayServer::Wayland && desktop == &Desktop::Gnome => {
                "Stopped. Start it with delphiscribe serve."
            }
            Some(false) => "Stopped on this session bus.",
            None => "Session D-Bus unavailable.",
        },
    );
}

fn installed_extension_version(directory: &str) -> Option<u64> {
    let metadata = fs::read(Path::new(directory).join("metadata.json")).ok()?;
    let manifest: serde_json::Value = serde_json::from_slice(&metadata).ok()?;
    manifest.get("version")?.as_u64()
}

async fn report_shortcuts(bus: &SessionBus) {
    let running = match shortcuts::read(&bus.connection).await {
        Ok(Some(running)) => running,
        Ok(None) => return,
        Err(_) => {
            println!("Shortcuts       Couldn’t read the running daemon’s shortcuts.");
            return;
        }
    };
    println!("Shortcuts       {}", running.summary());
    let Ok((saved, _)) = Settings::load_resolved(&shortcuts::KeyEnvironment::read()) else {
        println!("                Couldn’t compare with the saved settings.");
        return;
    };
    match running.compare(&saved) {
        Agreement::Matches => println!("                Matches saved settings."),
        Agreement::Unverified => {
            println!(
                "                Some recording shortcuts could not be verified against saved settings."
            );
        }
        Agreement::Differs => {
            println!(
                "                Saved shortcuts differ. {}",
                shortcuts::summary(
                    &saved.hotkey,
                    saved.edit_hotkey.as_deref(),
                    saved.peripheral_hotkey.as_deref(),
                ),
            );
            println!(
                "                Restart dictation to apply them. A --hotkey override takes precedence."
            );
        }
    }
}

pub async fn run() {
    let hints = SessionHints::from_env();
    let (logged_session, bus) = tokio::join!(graphical_session(&hints), SessionBus::open());
    let (server, desktop) = hints.detect(
        logged_session.as_ref(),
        bus.as_ref().is_some_and(|bus| bus.has(GNOME_SHELL)),
    );
    println!("System          {}", os());
    println!("Desktop         {} ({})", desktop.label(), server.label());

    report_adapter(server, &desktop, bus.as_ref()).await;
    if let Some(bus) = bus.as_ref().filter(|bus| bus.has(service::NAME)) {
        report_shortcuts(bus).await;
    }
    if server == DisplayServer::Wayland {
        report_wayland(&desktop).await;
        if let Some(bus) = bus.as_ref() {
            report_portals(bus).await;
        }
    }
    report_audio().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_desktops_without_masking_xwayland_or_headless() {
        for (name, expected) in [
            ("ubuntu:GNOME", Desktop::Gnome),
            ("Plasma", Desktop::Plasma),
            ("Sway", Desktop::Sway),
            ("Hyprland", Desktop::Hyprland),
            ("pop:COSMIC", Desktop::Cosmic),
            ("labwc", Desktop::Other("labwc".into())),
        ] {
            let hints = SessionHints {
                desktop: name.into(),
                wayland_display: true,
                x11_display: true,
                ..SessionHints::default()
            };
            assert_eq!(hints.detect(None, true), (DisplayServer::Wayland, expected));
        }
        let hints = SessionHints {
            session_type: "x11".into(),
            desktop: "KDE".into(),
            ..SessionHints::default()
        };
        assert_eq!(
            hints.detect(None, false),
            (DisplayServer::X11, Desktop::Plasma)
        );
        assert_eq!(
            SessionHints::default().detect(None, true),
            (DisplayServer::Headless, Desktop::Unknown)
        );
    }

    #[test]
    fn logind_does_not_promote_a_remote_shell_to_a_local_desktop() {
        let login = LogindSession {
            kind: "wayland".into(),
            desktop: "gnome".into(),
        };
        let hints = SessionHints {
            remote_shell: true,
            ..SessionHints::default()
        };
        assert_eq!(
            hints.detect(Some(&login), true),
            (DisplayServer::Headless, Desktop::Unknown)
        );
        assert_eq!(
            SessionHints::default().detect(Some(&login), false),
            (DisplayServer::Wayland, Desktop::Gnome)
        );
        let xwayland = SessionHints {
            x11_display: true,
            ..SessionHints::default()
        };
        assert_eq!(
            xwayland.detect(Some(&login), false),
            (DisplayServer::Wayland, Desktop::Gnome)
        );
    }

    #[test]
    fn wayland_diagnostics_count_only_registry_interfaces() {
        let globals = "\
interface: 'zwp_virtual_keyboard_manager_v1', version: 1, name: 14\n\
interface: 'zwlr_layer_shell_v1', version: 5, name: 16\n\
  label: 'ext_foreign_toplevel_list_v1'\n";
        assert_eq!(
            WaylandCapabilities::parse(globals),
            WaylandCapabilities {
                virtual_keyboard: true,
                layer_shell: true,
                window_list: false
            },
        );
    }

    #[test]
    fn classifies_missing_muted_and_monitor_sources() {
        let sources: Vec<PulseSource> = serde_json::from_str(
            r#"[
            {"name":"microphone","description":"USB Mic","monitor_source":"","mute":true},
            {"name":"speaker.monitor","monitor_source":"speaker"}
        ]"#,
        )
        .unwrap();
        assert_eq!(
            check_input(None, Some("microphone"), Some(&sources)),
            InputState::Muted("USB Mic")
        );
        assert_eq!(
            check_input(Some("previous-mic"), Some("microphone"), Some(&sources)),
            InputState::Missing("previous-mic")
        );
        assert_eq!(
            check_input(Some("speaker.monitor"), None, Some(&sources)),
            InputState::Monitor("speaker.monitor")
        );
        assert_eq!(
            check_input(Some("@DEFAULT_SOURCE@"), Some("other"), None),
            InputState::Unverified("other")
        );
    }

    #[test]
    fn recognizes_older_pactl_info_format() {
        let info = PulseInfo::from_text(
            "Server String: /tmp/pulse\nServer Name: pulseaudio\nDefault Source: alsa-input\n",
        )
        .unwrap();
        assert_eq!(info.server_name, "pulseaudio");
        assert_eq!(info.default_source_name.as_deref(), Some("alsa-input"));
    }
}
