mod app_styles;
mod audio;
mod autostart;
mod cleanup;
mod doctor;
mod edit;
mod gui;
mod history;
mod learned;
mod live;
mod model_store;
mod models;
mod phrase_cleanup;
mod profile;
mod recovery;
mod service;
mod settings;
mod shortcuts;
mod snippets;
mod sounds;
mod surrounding;
mod tips;
mod tray;
mod vocabulary;

use std::{
    io::{self, Read, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use tokio::signal::unix::{SignalKind, signal};

use crate::{
    models::{Engine, ModelConfig},
    profile::{BrowserContext, BrowserMessage, Profile},
    recovery::Recovery,
    service::{DictationService, EditorConfig, NAME, PATH},
    settings::{CleanupModel, DictationLanguage, Settings},
    vocabulary::Vocabulary,
};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[arg(long, global = true, env = "DELPHISCRIBE_ASR")]
    asr_model: Option<PathBuf>,
    /// Use this GGUF for English cleanup instead of the one chosen in Models.
    #[arg(long, global = true, env = "DELPHISCRIBE_CLEANUP")]
    cleanup_model: Option<PathBuf>,
    /// Override the saved dictation language.
    #[arg(long, global = true, value_enum)]
    language: Option<DictationLanguage>,
    #[arg(
        long,
        global = true,
        env = "DELPHISCRIBE_RUNTIME",
        default_value = ".runtime"
    )]
    runtime: PathBuf,
    #[arg(long, global = true)]
    cpu: bool,
    #[arg(long, global = true)]
    no_cleanup: bool,
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Run the local GNOME session daemon.
    Serve {
        #[arg(long)]
        hotkey: Option<String>,
        #[arg(long, env = "DELPHISCRIBE_DEVICE")]
        device: Option<String>,
        /// Insert stable English words during continuous speech.
        #[arg(long, env = "DELPHISCRIBE_LIVE")]
        live: bool,
        /// Use Standard phrase dictation for this launch.
        #[arg(long, conflicts_with = "live")]
        phrase: bool,
        /// Keep a private text-only checkpoint of the most recent dictation.
        #[arg(long)]
        save_last: bool,
    },
    /// Open native DelphiScribe settings.
    Settings {
        /// Open Learned words directly.
        #[arg(long)]
        words: bool,
        /// Open dictation history directly.
        #[arg(long, conflicts_with = "words")]
        history: bool,
    },
    /// Show a settings launcher in the KDE Plasma system tray.
    Tray,
    /// Check desktop, audio and dictation service availability.
    Doctor,
    /// Process a 16 kHz mono PCM16 WAV.
    Transcribe {
        file: PathBuf,
        #[arg(long, value_enum, default_value_t = Profile::Clean)]
        profile: Profile,
        #[arg(long)]
        json: bool,
    },
    /// Print the most recent result or saved recovery text.
    Last {
        #[arg(long)]
        raw: bool,
        /// Remove the text checkpoint saved by --save-last.
        #[arg(long, conflicts_with = "raw")]
        clear_saved: bool,
    },
    /// Clean each line of stdin with the cleanup model and print JSON lines.
    /// Used by the evals to time the cleanup step without speech recognition.
    #[command(hide = true)]
    CleanupText {
        #[arg(long, value_enum, default_value_t = Profile::Clean)]
        profile: Profile,
    },
    /// Rewrite text with the voice editing prompt. Reads JSON lines with
    /// `instruction` and `text` and prints JSON lines with the result and time.
    #[command(hide = true)]
    EditText,
    /// Download a catalog model by file name into the model folder. Used to
    /// prepare test profiles without opening Settings.
    #[command(hide = true)]
    FetchModel { filename: String },
    /// Chrome native messaging entry point.
    #[command(hide = true)]
    BrowserHost,
}

impl Cli {
    fn models(
        &self,
        live: bool,
        language: DictationLanguage,
        cleanup_choice: CleanupModel,
    ) -> Result<ModelConfig> {
        ensure!(
            !live || language.supports_live(),
            "Live English is unavailable for this language. Use Standard mode"
        );
        let own = model_store::directory()?;
        let asr_model = model_store::dictation_model(&own, live, language);
        let asr = self
            .asr_model
            .clone()
            .unwrap_or_else(|| own.join(asr_model.filename));
        // Cleanup runs for English phrase dictation only. Live English inserts
        // words while you speak, before a model could revise them.
        let cleanup = if live || self.no_cleanup || !language.is_english() {
            None
        } else {
            self.cleanup_model.clone().or_else(|| {
                model_store::cleanup_model(&own, cleanup_choice)
                    .map(|model| own.join(model.filename))
            })
        };
        if live {
            ensure!(
                asr.is_file(),
                "Live English model missing. Download it in DelphiScribe → Models or pass --asr-model"
            );
        } else {
            ensure!(
                asr.is_file(),
                "Standard model missing. Download it in DelphiScribe → Models or pass --asr-model"
            );
        }
        if let Some(model) = &cleanup {
            ensure!(
                model.is_file(),
                "Cleanup model missing. Check the --cleanup-model path or pass --no-cleanup"
            );
        }
        Ok(ModelConfig {
            asr,
            cleanup,
            cpu: self.cpu,
            live,
            language,
            native: self.runtime.join("transcribe"),
            llama: self.runtime.join("llama/llama-server"),
        })
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Action::Serve {
            hotkey,
            device,
            live,
            phrase,
            save_last,
        } => {
            let (settings, detected) = Settings::load_resolved(&shortcuts::KeyEnvironment::read())?;
            if let Some(key) = &detected.dictation {
                eprintln!("Auto-selected dictation key: {}", shortcuts::label(key));
            }
            if let Some(key) = &detected.edit {
                eprintln!("Auto-selected edit key: {}", shortcuts::label(key));
            }
            let language = cli.language.unwrap_or(settings.language);
            let live = *live || (!phrase && settings.live_english && language.supports_live());
            let config = cli.models(live, language, settings.cleanup_model)?;
            let recovery = save_last.then(Recovery::new).transpose()?;
            let hotkey = hotkey.clone().unwrap_or_else(|| settings.hotkey.clone());
            let dictation_label = shortcuts::label(&hotkey);
            let edit_label = shortcuts::label(settings.edit_key());
            let editor = EditorConfig {
                llama: cli.runtime.join("llama/llama-server"),
                model_dir: model_store::directory().ok(),
                model: cli.cleanup_model.clone(),
                cpu: cli.cpu,
            };
            let engine = tokio::task::spawn_blocking(move || Engine::load(&config)).await??;
            let backend = engine.backend.clone();
            let _connection = zbus::connection::Builder::session()?
                .name(NAME)?
                .serve_at(
                    PATH,
                    DictationService::new(
                        engine,
                        settings,
                        hotkey.clone(),
                        device.clone(),
                        editor,
                    )?
                    .with_recovery(recovery),
                )?
                .build()
                .await?;
            let mode = if live {
                "Live English"
            } else {
                "phrase dictation"
            };
            eprintln!(
                "DelphiScribe {mode} ready on {backend}. Tap or hold {dictation_label} to dictate and {edit_label} to edit, with the GNOME extension enabled."
            );
            let mut terminate = signal(SignalKind::terminate())?;
            tokio::select! {
                result = tokio::signal::ctrl_c() => result?,
                _ = terminate.recv() => (),
            }
        }
        Action::Settings { words, history } => {
            let page = if *words {
                gui::Page::Words
            } else if *history {
                gui::Page::History
            } else {
                gui::Page::General
            };
            gui::run(page)?;
        }
        Action::Tray => tray::run().await?,
        Action::Doctor => doctor::run().await,
        Action::Transcribe {
            file,
            profile,
            json,
        } => {
            let settings = Settings::load()?;
            let config = cli.models(
                false,
                cli.language.unwrap_or(settings.language),
                settings.cleanup_model,
            )?;
            let file = file.clone();
            let profile = *profile;
            let result = tokio::task::spawn_blocking(move || -> Result<_> {
                let samples = audio::load_wav(&file)?;
                let vocabulary = Vocabulary::new(&settings.custom_words)?;
                let mut engine = Engine::load(&config)?;
                eprintln!("Transcription backend: {}", engine.backend);
                engine.run(&samples, profile, &vocabulary, None)
            })
            .await??;
            if *json {
                println!("{}", serde_json::to_string_pretty(&result)?);
            } else {
                println!("{}", result.text);
            }
        }
        Action::Last { raw, clear_saved } => {
            if *clear_saved {
                Recovery::new()?.clear()?;
            } else {
                print!("{}", last_text(*raw).await?);
            }
        }
        Action::CleanupText { profile } => {
            let settings = Settings::load()?;
            let config = cli.models(false, DictationLanguage::English, settings.cleanup_model)?;
            let profile = *profile;
            tokio::task::spawn_blocking(move || cleanup_lines(&config, profile)).await??;
        }
        Action::EditText => {
            let weights = cli
                .cleanup_model
                .clone()
                .or_else(|| {
                    let dir = model_store::directory().ok()?;
                    model_store::edit_model(&dir).map(|model| dir.join(model.filename))
                })
                .context("No cleanup model. Download one in Models or pass --cleanup-model")?;
            let llama = cli.runtime.join("llama/llama-server");
            let cpu = cli.cpu;
            tokio::task::spawn_blocking(move || edit_lines(&llama, &weights, cpu)).await??;
        }
        Action::FetchModel { filename } => fetch_model(filename).await?,
        Action::BrowserHost => browser_host().await?,
    }
    Ok(())
}

fn cleanup_lines(config: &ModelConfig, profile: Profile) -> Result<()> {
    let weights = config
        .cleanup
        .as_ref()
        .context("No cleanup model. Download one in Models or pass --cleanup-model")?;
    let normalizer = models::Normalizer::start(&config.llama, weights, config.cpu)?;
    for line in io::stdin().lines() {
        let raw = line?;
        let rules = phrase_cleanup::correct(&phrase_cleanup::remove_fillers(&raw)).into_owned();
        let began = std::time::Instant::now();
        let result = normalizer.normalize(&rules, profile, None);
        let cleanup_ms = began.elapsed().as_millis();
        let (text, error) = match result {
            Ok(text) => (text, None),
            Err(error) => (rules.clone(), Some(format!("{error:#}"))),
        };
        println!(
            "{}",
            serde_json::json!({"raw": raw, "rules": rules, "text": text, "cleanup_ms": cleanup_ms, "fallback": error})
        );
    }
    Ok(())
}

fn edit_lines(llama: &std::path::Path, weights: &std::path::Path, cpu: bool) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct Request {
        instruction: String,
        text: String,
    }
    let began = std::time::Instant::now();
    let editor = models::Normalizer::start_for_editing(llama, weights, cpu)?;
    eprintln!(
        "Edit model {} ready in {} ms.",
        weights.file_name().unwrap_or_default().to_string_lossy(),
        began.elapsed().as_millis()
    );
    for line in io::stdin().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let request: Request = serde_json::from_str(&line).context("Read an edit request")?;
        let began = std::time::Instant::now();
        let result = editor.edit(&request.instruction, &request.text);
        let edit_ms = began.elapsed().as_millis();
        let (output, error) = match result {
            Ok(text) => (Some(text), None),
            Err(error) => (None, Some(format!("{error:#}"))),
        };
        println!(
            "{}",
            serde_json::json!({"instruction": request.instruction, "text": request.text, "output": output, "error": error, "edit_ms": edit_ms})
        );
    }
    Ok(())
}

async fn fetch_model(filename: &str) -> Result<()> {
    let model = model_store::CATALOG
        .into_iter()
        .find(|model| model.filename == filename)
        .context("Unknown model file name")?;
    let dir = model_store::directory()?;
    let cancel = std::sync::atomic::AtomicBool::new(false);
    model_store::install(&dir, model, false, &cancel, |_| ()).await?;
    eprintln!("Installed {} in {}", model.title, dir.display());
    Ok(())
}

async fn last_text(raw: bool) -> Result<String> {
    let current = async {
        let connection = zbus::Connection::session().await?;
        let text: String = service::proxy(&connection)
            .await?
            .call("Last", &(raw,))
            .await?;
        Ok(text)
    }
    .await;
    if current.as_ref().is_ok_and(|text| !text.is_empty()) {
        return current;
    }
    match Recovery::new()?.load(raw)? {
        Some(text) => Ok(text),
        None => current,
    }
}

async fn browser_host() -> Result<()> {
    let mut length = [0; 4];
    let mut input = io::stdin().lock();
    input.read_exact(&mut length)?;
    let length = u32::from_ne_bytes(length) as usize;
    ensure!((1..=1024).contains(&length), "invalid browser message size");
    let mut data = vec![0; length];
    input.read_exact(&mut data)?;
    let message: BrowserMessage = serde_json::from_slice(&data)?;
    let _validated = BrowserContext::new(message.clone())?;
    let connection = zbus::Connection::session().await?;
    let proxy = service::proxy(&connection).await?;
    let result: zbus::Result<()> = proxy
        .call("BrowserContext", &(message.profile.name(), &message.token))
        .await;
    let reply = if result.is_ok() {
        b"{\"ok\":true}".as_slice()
    } else {
        b"{\"ok\":false}".as_slice()
    };
    let mut output = io::stdout().lock();
    output.write_all(&(reply.len() as u32).to_ne_bytes())?;
    output.write_all(reply)?;
    output.flush()?;
    Ok(())
}
