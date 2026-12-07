use std::{env, fs, io::Write, path::PathBuf};

use anyhow::{Context, Result, ensure};

use crate::settings::Settings;

const MARKER: &str = "X-DelphiScribe-Managed=true";

fn path() -> Result<PathBuf> {
    Ok(Settings::config_directory()?
        .join("autostart/org.delphiscribe.DelphiScribe.Autostart.desktop"))
}

fn owns_entry(path: &std::path::Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(metadata) => {
            ensure!(
                metadata.is_file() && fs::read_to_string(path)?.lines().any(|line| line == MARKER),
                "A different launcher already uses this login entry"
            );
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("Read the login launcher"),
    }
}

pub fn enabled() -> Result<bool> {
    owns_entry(&path()?)
}

pub fn set_enabled(enabled: bool) -> Result<()> {
    let path = path()?;
    if enabled == owns_entry(&path)? {
        return Ok(());
    }
    if !enabled {
        fs::remove_file(path).context("Remove the login launcher")?;
        return Ok(());
    }

    let launcher = env::var("DELPHISCRIBE_LAUNCHER")
        .context("Open Settings from the DelphiScribe launcher")?;
    ensure!(
        std::path::Path::new(&launcher).is_absolute()
            && std::path::Path::new(&launcher).is_file()
            && !launcher.chars().any(char::is_control),
        "The DelphiScribe launcher could not be located"
    );
    let exec = launcher
        .replace('\\', "\\\\\\\\")
        .replace('"', "\\\\\"")
        .replace('`', "\\\\`")
        .replace('$', "\\\\$")
        .replace('%', "%%");
    let directory = path.parent().context("Find the login launcher folder")?;
    fs::create_dir_all(directory).context("Create the login launcher folder")?;
    let mut entry = tempfile::NamedTempFile::new_in(directory)?;
    write!(
        entry,
        "[Desktop Entry]\nType=Application\nName=DelphiScribe\nExec=\"{exec}\" serve\nTerminal=false\n{MARKER}\n"
    )?;
    entry
        .persist_noclobber(path)
        .context("Save the login launcher")?;
    Ok(())
}
