mod audio;
mod doctor;
mod gui;
mod learned;
mod live;
mod models;
mod profile;
mod recovery;
mod service;
mod settings;
mod sounds;
mod surrounding;
mod vocabulary;

use std::{
    env,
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
    service::{DictationService, NAME, PATH},
    settings::Settings,
    vocabulary::Vocabulary,
};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[arg(long, global = true, env = "DELPHISCRIBE_ASR")]
    asr_model: Option<PathBuf>,
    #[arg(long, global = true, env = "DELPHISCRIBE_CLEANUP")]
    cleanup_model: Option<PathBuf>,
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
    },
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
    fn models(&self, live: bool) -> Result<ModelConfig> {
        let home = env::var_os("HOME").context("HOME is not set")?;
        let data = env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(home).join(".local/share"));
        let own = data.join("delphiscribe/models");
        let asr_name = if live {
            "parakeet-unified-en-0.6b-Q4_K_M.gguf"
        } else {
            "cohere-transcribe-03-2026-Q4_K_M.gguf"
        };
        let asr = self.asr_model.clone().unwrap_or_else(|| own.join(asr_name));
        let cleanup = (!live && !self.no_cleanup).then(|| {
            self.cleanup_model
                .clone()
                .unwrap_or_else(|| own.join("s1-mini-q4_k_m.gguf"))
        });
        if live {
            ensure!(
                asr.is_file(),
                "Live English model missing. Run ./scripts/install-live-model or pass --asr-model"
            );
        } else {
            ensure!(
                asr.is_file(),
                "Cohere GGUF not found. Pass --asr-model or see README.md"
            );
        }
        if let Some(model) = &cleanup {
            ensure!(
                model.is_file(),
                "S1-mini GGUF not found. Pass --cleanup-model, or --no-cleanup for literal output"
            );
        }
        Ok(ModelConfig {
            asr,
            cleanup,
            cpu: self.cpu,
            live,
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
            let live = *live || (!phrase && settings.live_english);
            let config = cli.models(live)?;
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
        Action::Settings { words } => gui::run(*words)?,
        Action::Doctor => doctor::run().await,
        Action::Transcribe {
            file,
            profile,
            json,
        } => {
            let config = cli.models(false)?;
            let file = file.clone();
            let profile = *profile;
            let result = tokio::task::spawn_blocking(move || -> Result<_> {
                let samples = audio::load_wav(&file)?;
                let vocabulary = Vocabulary::new(&Settings::load()?.custom_words)?;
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
