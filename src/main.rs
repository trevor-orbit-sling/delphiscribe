mod app_styles;
mod audio;
mod autostart;
mod doctor;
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
mod tray;
mod vocabulary;

use std::{
    io::{self, Read, Write},
    path::PathBuf,
};

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use tokio::signal::unix::{SignalKind, signal};

use crate::{
    models::{Engine, ModelConfig},
    profile::{BrowserContext, BrowserMessage, Profile},
    recovery::Recovery,
    service::{DictationService, NAME, PATH},
    settings::{DictationLanguage, Settings},
    vocabulary::Vocabulary,
};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[arg(long, global = true, env = "DELPHISCRIBE_ASR")]
    asr_model: Option<PathBuf>,
    /// Use a local GGUF model for English cleanup in Standard mode.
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
    /// Chrome native messaging entry point.
    #[command(hide = true)]
    BrowserHost,
}

impl Cli {
    fn models(&self, live: bool, language: DictationLanguage) -> Result<ModelConfig> {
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
        let cleanup = if live || self.no_cleanup || !language.is_english() {
            None
        } else {
            self.cleanup_model.clone()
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
            let settings = Settings::load()?;
            let language = cli.language.unwrap_or(settings.language);
            let live = *live || (!phrase && settings.live_english && language.supports_live());
            let config = cli.models(live, language)?;
            let recovery = save_last.then(Recovery::new).transpose()?;
            let hotkey = hotkey.clone().unwrap_or_else(|| settings.hotkey.clone());
            let engine = tokio::task::spawn_blocking(move || Engine::load(&config)).await??;
            let backend = engine.backend.clone();
            let _connection = zbus::connection::Builder::session()?
                .name(NAME)?
                .serve_at(
                    PATH,
                    DictationService::new(engine, settings, hotkey.clone(), device.clone())?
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
                "DelphiScribe {mode} ready on {backend}. Hold {hotkey} with the GNOME extension enabled."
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
            let config = cli.models(false, cli.language.unwrap_or(settings.language))?;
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
        Action::BrowserHost => browser_host().await?,
    }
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
