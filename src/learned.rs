use std::{collections::BTreeSet, fs, io, path::PathBuf, sync::LazyLock};

use anyhow::{Context, Result};
use regex::Regex;

static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\p{L}[\p{L}\p{M}\p{N}-]{2,39}").unwrap());
const LIMIT: usize = 60;

fn directory() -> Result<PathBuf> {
    Ok(crate::settings::Settings::path()?
        .parent()
        .context("settings directory missing")?
        .join("learned-suggestions"))
}

fn key(word: &str) -> String {
    word.to_lowercase()
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn suggestions() -> Vec<String> {
    let Ok(directory) = directory() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(directory.join("pending")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|entry| !directory.join("dismissed").join(entry.file_name()).exists())
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .take(LIMIT)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn dismiss(word: &str) -> Result<()> {
    let directory = directory()?;
    fs::create_dir_all(directory.join("dismissed"))?;
    let name = key(word);
    fs::write(directory.join("dismissed").join(&name), [])?;
    match fs::remove_file(directory.join("pending").join(name)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

pub fn observe(text: &str, known: &[crate::settings::CustomWord]) {
    if let Err(error) = store(text, known) {
        eprintln!("Couldn’t save learned word suggestions ({error:#}).");
    }
}

fn store(text: &str, known: &[crate::settings::CustomWord]) -> Result<()> {
    let directory = directory()?;
    let pending = directory.join("pending");
    fs::create_dir_all(&pending)?;
    let mut count = fs::read_dir(&pending)?.count();
    let mut previous = 0;
    for token in WORD.find_iter(text) {
        let word = token.as_str();
        let preceding = &text[previous..token.start()];
        previous = token.end();
        let inner_capital = word.chars().skip(1).any(char::is_uppercase);
        let noun = token.start() > 0
            && preceding.chars().all(char::is_whitespace)
            && word.starts_with(char::is_uppercase);
        if !(inner_capital || noun)
            || known
                .iter()
                .any(|entry| entry.word.to_lowercase() == word.to_lowercase())
        {
            continue;
        }
        if count >= LIMIT {
            break;
        }
        let name = key(word);
        if pending.join(&name).exists() || directory.join("dismissed").join(&name).exists() {
            continue;
        }
        let mut entry = tempfile::NamedTempFile::new_in(&pending)?;
        use std::io::Write;
        entry.write_all(word.as_bytes())?;
        match entry.persist_noclobber(pending.join(name)) {
            Ok(_) => count += 1,
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}
