use std::{
    fs::File,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use tempfile::TempDir;
use transcribe_cpp::{Backend, Model, ModelOptions, RunOptions, Session, Stream};

use std::sync::Arc;

use crate::{
    audio::trim_silence, cleanup, edit, live, phrase_cleanup, profile::Profile,
    settings::DictationLanguage, vocabulary::Vocabulary,
};

pub struct ModelConfig {
    pub asr: PathBuf,
    pub cleanup: Option<PathBuf>,
    pub native: PathBuf,
    pub llama: PathBuf,
    pub cpu: bool,
    pub live: bool,
    pub language: DictationLanguage,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Transcript {
    pub raw: String,
    pub text: String,
    pub asr_ms: u128,
    pub cleanup_ms: u128,
    pub cleanup_fallback: bool,
}

pub struct Engine {
    session: Session,
    normalizer: Option<Arc<Normalizer>>,
    pub backend: String,
    pub live: bool,
    options: RunOptions,
    traditional: Option<opencc_fmmseg::OpenCC>,
    english: bool,
}

impl Engine {
    pub fn load(config: &ModelConfig) -> Result<Self> {
        transcribe_cpp::init_backends(&config.native).context("load transcription runtime")?;
        let model = Model::load_with(
            &config.asr,
            &ModelOptions {
                backend: if config.cpu {
                    Backend::Cpu
                } else {
                    Backend::Auto
                },
                ..Default::default()
            },
        )
        .with_context(|| format!("load transcription model {}", config.asr.display()))?;
        let backend = model.backend().to_string();
        let mut session = model.session()?;
        let options = RunOptions {
            language: Some(config.language.code().to_owned()),
            ..Default::default()
        };
        // Pay the first graph allocation before the hotkey is advertised.
        let normalizer = if config.live {
            ensure!(
                model.capabilities()?.supports_streaming,
                "Live English requires a streaming Parakeet Unified model"
            );
            let mut stream = live::open(&mut session).context("open live transcription")?;
            stream
                .feed(&vec![0.0; live::WARM_SAMPLES])
                .context("warm live transcription")?;
            stream.finalize().context("finalize live warm-up")?;
            None
        } else {
            session
                .run(&vec![0.0; 8_000], &options)
                .context("warm transcription")?;
            // Dictation still works without cleanup, so a worker that cannot
            // start is reported and skipped rather than stopping the service.
            config.cleanup.as_ref().and_then(|weights| {
                let began = Instant::now();
                match Normalizer::start(&config.llama, weights, config.cpu) {
                    Ok(normalizer) => {
                        eprintln!(
                            "Cleanup model {} ready in {} ms.",
                            weights.file_name().unwrap_or_default().to_string_lossy(),
                            began.elapsed().as_millis()
                        );
                        Some(Arc::new(normalizer))
                    }
                    Err(error) => {
                        eprintln!(
                            "Cleanup model unavailable. Using rule-based cleanup ({error:#})."
                        );
                        None
                    }
                }
            })
        };
        Ok(Self {
            session,
            normalizer,
            backend,
            live: config.live,
            options,
            traditional: (config.language == DictationLanguage::TaiwanMandarin)
                .then(opencc_fmmseg::OpenCC::new),
            english: config.language.is_english(),
        })
    }

    pub fn cleanup_available(&self) -> bool {
        self.normalizer.is_some()
    }

    /// The running cleanup worker, so voice editing can share it when it uses
    /// the same model.
    pub fn normalizer(&self) -> Option<Arc<Normalizer>> {
        self.normalizer.clone()
    }

    pub fn stream(&mut self) -> Result<Stream<'_>> {
        Ok(live::open(&mut self.session)?)
    }

    pub fn run(
        &mut self,
        samples: &[f32],
        profile: Profile,
        vocabulary: &Vocabulary,
        editor_context: Option<&str>,
    ) -> Result<Transcript> {
        self.run_unless(samples, profile, vocabulary, editor_context, |_| false)
    }

    /// Like `run`, but skips cleanup when `keep_raw` accepts the transcript.
    pub fn run_unless(
        &mut self,
        samples: &[f32],
        profile: Profile,
        vocabulary: &Vocabulary,
        editor_context: Option<&str>,
        keep_raw: impl Fn(&str) -> bool,
    ) -> Result<Transcript> {
        let samples = trim_silence(samples);
        if samples.len() < 1_600 {
            return Ok(Transcript::default());
        }
        let began = Instant::now();
        let raw = self
            .session
            .run(samples, &self.options)?
            .text
            .trim()
            .to_owned();
        let asr_ms = began.elapsed().as_millis();
        let tidy = profile != Profile::Literal && self.english;
        let text = match &self.traditional {
            Some(converter) => vocabulary.apply(&converter.s2twp(&raw, true)),
            // Hesitation sounds and explicit number corrections are removed by
            // rule first: it is instant and still applies if the model fails.
            None if tidy => vocabulary.apply(&phrase_cleanup::correct(
                &phrase_cleanup::remove_fillers(&raw),
            )),
            None => vocabulary.apply(&raw),
        };
        let mut result = Transcript {
            text,
            raw,
            asr_ms,
            ..Transcript::default()
        };
        if (tidy && !result.text.is_empty() && !keep_raw(&result.raw))
            && let Some(normalizer) = &self.normalizer
        {
            let began = Instant::now();
            match normalizer.normalize(&result.text, profile, editor_context) {
                Ok(text) => result.text = vocabulary.apply(&text),
                Err(error) => {
                    eprintln!("Cleanup unavailable. Using the original transcript ({error:#}).");
                    result.cleanup_fallback = true;
                }
            }
            result.cleanup_ms = began.elapsed().as_millis();
        }
        Ok(result)
    }
}

pub struct Normalizer {
    child: Child,
    http: Client,
    cpu: bool,
    model: PathBuf,
    _runtime: TempDir,
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Message,
    finish_reason: String,
}

#[derive(Deserialize)]
struct Message {
    content: String,
}

impl Normalizer {
    pub fn start(binary: &Path, model: &Path, cpu: bool) -> Result<Self> {
        let normalizer = Self::launch(binary, model, cpu)?;
        // Warm the shared prompt prefix so the first dictation reuses its cache.
        normalizer
            .complete(
                "um so this is a warm up",
                Profile::Clean,
                None,
                Duration::from_secs(60),
            )
            .context("warm the cleanup model")?;
        Ok(normalizer)
    }

    /// Start a worker for voice editing only. It skips the cleanup warm-up,
    /// which would fill the prompt cache with the wrong prompt.
    pub fn start_for_editing(binary: &Path, model: &Path, cpu: bool) -> Result<Self> {
        Self::launch(binary, model, cpu)
    }

    /// The model file this worker runs.
    pub fn model(&self) -> &Path {
        &self.model
    }

    fn launch(binary: &Path, model: &Path, cpu: bool) -> Result<Self> {
        let runtime = tempfile::Builder::new().prefix("delphiscribe-").tempdir()?;
        let socket = runtime.path().join("cleanup.sock");
        let binary = binary.canonicalize().context("locate llama-server")?;
        let model = model.canonicalize().context("locate cleanup model")?;
        let log = File::create(runtime.path().join("cleanup.log"))?;
        let http = Client::builder()
            .unix_socket(socket.as_path())
            .no_proxy()
            .connect_timeout(Duration::from_millis(300))
            .build()?;
        let child = Command::new(&binary)
            .current_dir(binary.parent().context("locate llama-server runtime")?)
            .env_remove("LD_LIBRARY_PATH")
            .args(["--offline", "--host"])
            .arg(&socket)
            .arg("-m")
            .arg(&model)
            .args(["--n-gpu-layers", if cpu { "0" } else { "all" }])
            .args([
                "--parallel",
                "1",
                "--ctx-size",
                "4096",
                "--jinja",
                "--chat-template-kwargs",
                r#"{"enable_thinking":false}"#,
                "--temp",
                "0",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .context("start the local cleanup worker")?;
        let mut normalizer = Self {
            child,
            http,
            cpu,
            model,
            _runtime: runtime,
        };
        let started = Instant::now();
        loop {
            if normalizer
                .http
                .get("http://localhost/health")
                .send()
                .is_ok_and(|response| response.status().is_success())
            {
                break;
            }
            if normalizer.child.try_wait()?.is_some() || started.elapsed() > Duration::from_secs(60)
            {
                let details =
                    std::fs::read_to_string(normalizer._runtime.path().join("cleanup.log"))
                        .unwrap_or_default();
                let tail = details.lines().rev().take(8).collect::<Vec<_>>();
                bail!("Cleanup worker failed to start: {}", tail.join(" | "));
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(normalizer)
    }

    /// Rewrite `text` as the spoken `instruction` asks. Returns the checked
    /// replacement, with the original's surrounding spaces kept.
    pub fn edit(&self, instruction: &str, text: &str) -> Result<String> {
        let completion: Completion = self
            .http
            .post("http://localhost/v1/chat/completions")
            .timeout(edit::budget(text, self.cpu))
            .json(&serde_json::json!({
                "temperature": 0,
                "max_tokens": edit::max_tokens(text),
                "cache_prompt": true,
                "messages": edit::messages(instruction, text),
            }))
            .send()?
            .error_for_status()?
            .json()?;
        let choice = completion
            .choices
            .into_iter()
            .next()
            .context("empty rewrite response")?;
        ensure!(
            choice.finish_reason != "length",
            "the rewrite reached its output limit"
        );
        edit::sanitize(&choice.message.content, text, instruction)
            .map_err(|reason| anyhow::anyhow!(reason))
    }

    pub fn normalize(
        &self,
        text: &str,
        profile: Profile,
        editor_context: Option<&str>,
    ) -> Result<String> {
        // About 25 words per second on a GPU, with room for a busy desktop.
        let words = text.split_whitespace().count() as u64;
        let mut budget = Duration::from_millis((1_500 + 60 * words).min(8_000));
        if self.cpu {
            budget *= 4;
        }
        let reply = self.complete(text, profile, editor_context, budget)?;
        if let Err(reason) = cleanup::accept(text, &reply) {
            bail!("rejected the model reply because the {reason}: {reply:?}");
        }
        Ok(reply)
    }

    fn complete(
        &self,
        text: &str,
        profile: Profile,
        editor_context: Option<&str>,
        budget: Duration,
    ) -> Result<String> {
        let completion: Completion = self
            .http
            .post("http://localhost/v1/chat/completions")
            .timeout(budget)
            .json(&serde_json::json!({
                "temperature": 0,
                "max_tokens": cleanup::max_tokens(text),
                "cache_prompt": true,
                "messages": cleanup::messages(text, profile, editor_context),
            }))
            .send()?
            .error_for_status()?
            .json()?;
        let choice = completion
            .choices
            .into_iter()
            .next()
            .context("empty cleanup response")?;
        ensure!(
            choice.finish_reason != "length",
            "cleanup reached its output limit"
        );
        let text = cleanup::tidy_reply(&choice.message.content);
        ensure!(!text.is_empty(), "cleanup returned empty text");
        Ok(text)
    }
}

impl Drop for Normalizer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
