use std::{env, path::PathBuf, sync::Arc};

use anyhow::{Context, Result};
use ksni::{Icon, MenuItem, TrayMethods, menu::StandardItem};
use tokio::{
    process::Command,
    signal::unix::{SignalKind, signal},
    sync::Notify,
};

const ID: &str = "org.delphiscribe.DelphiScribe";
const TRAY_NAME: &str = "org.delphiscribe.DelphiScribe.Tray";
const MARK: &[u8] = include_bytes!("../assets/brand/delphiscribe.png");

struct SettingsTray {
    executable: PathBuf,
    icons: Vec<Icon>,
    quit: Arc<Notify>,
}

impl SettingsTray {
    fn open(&self, words: bool) {
        let mut command = Command::new(&self.executable);
        command.arg("settings");
        if words {
            command.arg("--words");
        }
        tokio::spawn(async move {
            match command.status().await {
                Ok(status) if status.success() => {}
                Ok(status) => eprintln!("DelphiScribe Settings exited with {status}"),
                Err(error) => eprintln!("Couldn’t open DelphiScribe Settings: {error}"),
            }
        });
    }
}

impl ksni::Tray for SettingsTray {
    fn id(&self) -> String {
        ID.into()
    }

    fn title(&self) -> String {
        "DelphiScribe".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        self.open(false);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Settings".into(),
                activate: Box::new(|tray: &mut Self| tray.open(false)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Words & snippets".into(),
                activate: Box::new(|tray: &mut Self| tray.open(true)),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit DelphiScribe tray".into(),
                activate: Box::new(|tray: &mut Self| tray.quit.notify_one()),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub async fn run() -> Result<()> {
    let _owner = match zbus::connection::Builder::session()?
        .allow_name_replacements(false)
        .replace_existing_names(false)
        .name(TRAY_NAME)?
        .build()
        .await
    {
        Ok(owner) => owner,
        Err(zbus::Error::NameTaken) => return Ok(()),
        Err(error) => return Err(error).context("Reserve the DelphiScribe tray name"),
    };

    let mark = image::load_from_memory_with_format(MARK, image::ImageFormat::Png)
        .context("Read the DelphiScribe icon")?;
    let icons = [16, 22, 32, 44]
        .into_iter()
        .map(|size| {
            let mut data = mark
                .resize_exact(size, size, image::imageops::FilterType::Lanczos3)
                .into_rgba8()
                .into_raw();
            for pixel in data.chunks_exact_mut(4) {
                pixel.rotate_right(1);
            }
            Icon {
                width: size as i32,
                height: size as i32,
                data,
            }
        })
        .collect();
    let quit = Arc::new(Notify::new());
    let tray = SettingsTray {
        executable: env::current_exe().context("Locate DelphiScribe Settings")?,
        icons,
        quit: Arc::clone(&quit),
    }
    .spawn()
    .await
    .context("Show the tray icon in a desktop with a StatusNotifier host, such as KDE Plasma")?;

    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = tokio::signal::ctrl_c() => result?,
        _ = terminate.recv() => (),
        _ = quit.notified() => (),
    }
    tray.shutdown().await;
    Ok(())
}
