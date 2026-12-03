use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

use anyhow::{Context, Result};
use tokio::{sync::mpsc, task::JoinHandle};
use zbus::{fdo, interface, message::Header};

use crate::{
    audio::Recording,
    learned, live,
    models::{Engine, Transcript},
    profile::{BrowserContext, BrowserMessage, Profile},
    recovery::Recovery,
    settings::{CleanupContext, Settings},
    sounds::{Cue, Sounds},
    surrounding,
    vocabulary::Vocabulary,
};

pub const NAME: &str = "org.delphiscribe.DelphiScribe";
pub const PATH: &str = "/org/delphiscribe/DelphiScribe";

#[derive(Default)]
enum Operation {
    #[default]
    Idle,
    Recording(Box<Active>),
    Processing(Arc<Session>),
}

struct Active {
    session: Arc<Session>,
    audio: Recording,
    segments: mpsc::UnboundedSender<Vec<f32>>,
    worker: JoinHandle<()>,
    sound_volume: u8,
}

struct Session {
    token: u64,
    window: u64,
    browser_token: Option<String>,
    profile: Profile,
    auto_insert: bool,
    pid: u32,
    sender: String,
    cancelled: AtomicBool,
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    pending: String,
    transcript: Transcript,
    blocked: bool,
    offered: bool,
    error: Option<anyhow::Error>,
}

#[derive(Default)]
struct State {
    next_token: u64,
    operation: Operation,
    browser: Option<BrowserContext>,
    latest_session: Option<Arc<Session>>,
    last: Transcript,
    sounds: Sounds,
}

pub struct DictationService {
    state: Mutex<State>,
    engine: Arc<Mutex<Engine>>,
    cleanup_available: bool,
    live: bool,
    recovery: Option<Recovery>,
    hotkey: String,
    device_override: Option<String>,
    settings: Mutex<RuntimeSettings>,
}

struct RuntimeSettings {
    settings: Settings,
    vocabulary: Arc<Vocabulary>,
}

impl RuntimeSettings {
    fn reload(&mut self) -> Result<()> {
        let settings = Settings::load()?;
        if settings.custom_words != self.settings.custom_words {
            self.vocabulary = Arc::new(Vocabulary::new(&settings.custom_words)?);
        }
        self.settings = settings;
        Ok(())
    }
}

impl DictationService {
    pub fn new(
        engine: Engine,
        settings: Settings,
        hotkey: String,
        device_override: Option<String>,
    ) -> Result<Self> {
        let cleanup_available = engine.cleanup_available();
        let live = engine.live;
        let vocabulary = Arc::new(Vocabulary::new(&settings.custom_words)?);
        Ok(Self {
            state: Mutex::new(State::default()),
            engine: Arc::new(Mutex::new(engine)),
            cleanup_available,
            live,
            recovery: None,
            hotkey,
            device_override,
            settings: Mutex::new(RuntimeSettings {
                settings,
                vocabulary,
            }),
        })
    }

    pub fn with_recovery(mut self, recovery: Option<Recovery>) -> Self {
        self.recovery = recovery;
        self
    }

    fn start_recording(
        &self,
        app: &str,
        window: u64,
        pid: u32,
        sender: &str,
    ) -> Result<(u64, String)> {
        anyhow::ensure!(window != 0, "A focused window is required");
        let mut state = self.state.lock().unwrap();
        anyhow::ensure!(
            matches!(state.operation, Operation::Idle),
            "A dictation is already active"
        );
        let (settings, vocabulary) = {
            let mut active = self.settings.lock().unwrap();
            if let Err(error) = active.reload() {
                eprintln!("Couldn’t reload DelphiScribe settings ({error:#}).");
            }
            (active.settings.clone(), Arc::clone(&active.vocabulary))
        };
        let context = BrowserContext::is_browser(app)
            .then_some(state.browser.as_ref())
            .flatten()
            .and_then(BrowserContext::fresh);
        let profile = if self.live {
            Profile::Literal
        } else {
            settings.profile.unwrap_or_else(|| {
                context.map_or_else(|| Profile::for_app(app), |value| value.profile)
            })
        };
        let browser_token = context.map(|value| value.token.clone());
        let device = self
            .device_override
            .as_deref()
            .or(settings.device.as_deref());
        let (segments, receiver) = mpsc::unbounded_channel();
        let audio = if self.live {
            Recording::start_live(device, segments.clone())?
        } else if settings.auto_insert {
            Recording::start_with_segments(device, Some(segments.clone()))?
        } else {
            Recording::start(device)?
        };
        state.next_token = state.next_token.wrapping_add(1).max(1);
        let token = state.next_token;
        let session = Arc::new(Session {
            token,
            window,
            browser_token,
            profile,
            auto_insert: settings.auto_insert,
            pid,
            sender: sender.to_owned(),
            cancelled: AtomicBool::new(false),
            progress: Mutex::new(Progress::default()),
        });
        let sound_volume = if settings.sounds {
            settings.sound_volume
        } else {
            0
        };
        if sound_volume > 0 {
            state.sounds.play(Cue::Start, sound_volume);
        }
        let engine = Arc::clone(&self.engine);
        let work_session = Arc::clone(&session);
        let recovery = self.recovery.as_ref().map(Recovery::start_session);
        let worker = if self.live {
            tokio::task::spawn_blocking(move || {
                process_live(
                    engine,
                    work_session,
                    receiver,
                    &vocabulary,
                    recovery.as_ref(),
                );
            })
        } else {
            tokio::spawn(process_segments(
                engine,
                work_session,
                receiver,
                vocabulary,
                settings,
                self.cleanup_available,
                recovery,
            ))
        };
        state.latest_session = Some(Arc::clone(&session));
        state.operation = Operation::Recording(Box::new(Active {
            session,
            audio,
            segments,
            worker,
            sound_volume,
        }));
        Ok((token, profile.name().into()))
    }

    fn target_is_safe(
        state: &State,
        session: &Session,
        progress: &mut Progress,
        window: u64,
    ) -> bool {
        let latest = state.browser.as_ref().and_then(BrowserContext::fresh);
        if window != session.window
            || session
                .browser_token
                .as_ref()
                .is_some_and(|before| latest.is_none_or(|after| before != &after.token))
        {
            progress.blocked = true;
        }
        !progress.blocked
    }

    fn take_pending(state: &mut State, session: &Session, window: u64) -> (String, bool) {
        let mut progress = session.progress.lock().unwrap();
        let safe = Self::target_is_safe(state, session, &mut progress, window);
        if !progress.pending.is_empty() {
            state.last = progress.transcript.clone();
            progress.offered |= safe;
        }
        (std::mem::take(&mut progress.pending), safe)
    }
}

#[interface(name = "org.delphiscribe.DelphiScribe")]
impl DictationService {
    fn config(&self) -> &str {
        &self.hotkey
    }

    fn toggle_shortcut(&self) -> String {
        self.settings
            .lock()
            .unwrap()
            .settings
            .toggle_hotkey
            .clone()
            .unwrap_or_default()
    }

    fn start(&self, app: &str, window: u64) -> fdo::Result<(u64, String)> {
        self.start_recording(app, window, 0, "").map_err(failed)
    }

    fn start_with_context(
        &self,
        app: &str,
        window: u64,
        pid: u32,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<(u64, String)> {
        let sender = header
            .sender()
            .map(|name| name.as_str())
            .unwrap_or_default();
        self.start_recording(app, window, pid, sender)
            .map_err(failed)
    }

    fn next(&self, token: u64, window: u64) -> (String, bool) {
        let mut state = self.state.lock().unwrap();
        let Operation::Recording(active) = &state.operation else {
            return (String::new(), false);
        };
        if active.session.token != token {
            return (String::new(), false);
        }
        if !active.session.auto_insert {
            return (String::new(), true);
        }
        let session = Arc::clone(&active.session);
        Self::take_pending(&mut state, &session, window)
    }

    fn check_destination(&self, token: u64, window: u64) -> bool {
        let state = self.state.lock().unwrap();
        state.latest_session.as_ref().is_some_and(|session| {
            session.token == token
                && !session.cancelled.load(Ordering::Relaxed)
                && Self::target_is_safe(
                    &state,
                    session,
                    &mut session.progress.lock().unwrap(),
                    window,
                )
        })
    }

    async fn preceding_text(&self, pid: u32, #[zbus(header)] header: Header<'_>) -> (String, bool) {
        let sender = header
            .sender()
            .map(|name| name.as_str())
            .unwrap_or_default();
        let session = self.state.lock().unwrap().latest_session.clone();
        let Some(session) = session.filter(|session| {
            pid != 0 && session.pid == pid && !sender.is_empty() && session.sender == sender
        }) else {
            return (String::new(), false);
        };
        let available = || {
            !session.cancelled.load(Ordering::Relaxed) && !session.progress.lock().unwrap().blocked
        };
        if !available() {
            return (String::new(), false);
        }
        // Spacing only needs the characters immediately left of the insertion point.
        match surrounding::read(pid, 4, false).await {
            Some(text) if available() => (text, true),
            _ => (String::new(), false),
        }
    }

    async fn finish(&self, token: u64, window: u64) -> fdo::Result<(String, bool)> {
        let active = {
            let mut state = self.state.lock().unwrap();
            let Operation::Recording(active) = &state.operation else {
                return Err(failed("Recording is no longer active"));
            };
            if active.session.token != token {
                return Err(failed("Recording is no longer active"));
            }
            let session = Arc::clone(&active.session);
            match std::mem::replace(&mut state.operation, Operation::Processing(session)) {
                Operation::Recording(active) => *active,
                _ => unreachable!(),
            }
        };
        let Active {
            session,
            audio,
            segments,
            worker,
            sound_volume,
        } = active;
        let capture = tokio::task::spawn_blocking(move || audio.finish())
            .await
            .context("finish microphone capture")
            .and_then(|result| result);
        if sound_volume > 0 && !session.cancelled.load(Ordering::Relaxed) {
            self.state
                .lock()
                .unwrap()
                .sounds
                .play(Cue::Stop, sound_volume);
        }
        let capture_error = match capture {
            Ok(capture) => {
                if !capture.samples.is_empty() {
                    let _ = segments.send(capture.samples);
                }
                capture.issue
            }
            Err(error) => Some(error),
        };
        drop(segments);
        let worker_error = worker.await.err();
        let mut state = self.state.lock().unwrap();
        state.operation = Operation::Idle;
        if session.cancelled.load(Ordering::Relaxed) {
            return Ok((String::new(), false));
        }
        let result = Self::take_pending(&mut state, &session, window);
        let progress = session.progress.lock().unwrap();
        if !progress.transcript.raw.is_empty() {
            state.last = progress.transcript.clone();
        }
        if progress.transcript.raw.is_empty() {
            if let Some(error) = capture_error.as_ref().or(progress.error.as_ref()) {
                return Err(failed(error));
            }
            if let Some(error) = worker_error {
                return Err(failed(error));
            }
        } else if let Some(error) = capture_error {
            eprintln!("Microphone capture ended early ({error:#}).");
        }
        Ok(result)
    }

    fn cancel(&self, token: u64) -> bool {
        let mut state = self.state.lock().unwrap();
        match &state.operation {
            Operation::Recording(active) if active.session.token == token => {
                active.session.cancelled.store(true, Ordering::Relaxed);
                let recording = std::mem::take(&mut state.operation);
                drop(state);
                drop(recording);
                true
            }
            Operation::Processing(session) if session.token == token => {
                session.cancelled.store(true, Ordering::Relaxed);
                true
            }
            _ => false,
        }
    }

    fn levels(&self, token: u64) -> Vec<f64> {
        match &self.state.lock().unwrap().operation {
            Operation::Recording(active) if active.session.token == token => active.audio.levels(),
            _ => Vec::new(),
        }
    }

    fn is_idle(&self) -> bool {
        matches!(self.state.lock().unwrap().operation, Operation::Idle)
    }

    fn last(&self, raw: bool) -> String {
        let state = self.state.lock().unwrap();
        let current = match &state.operation {
            Operation::Recording(active) => Some(&active.session),
            Operation::Processing(session) => Some(session),
            Operation::Idle => None,
        };
        if let Some(session) = current.filter(|session| !session.cancelled.load(Ordering::Relaxed))
        {
            let progress = session.progress.lock().unwrap();
            if !progress.transcript.raw.is_empty() {
                return transcript_text(&progress.transcript, raw).to_owned();
            }
        }
        transcript_text(&state.last, raw).to_owned()
    }

    fn browser_context(&self, category: &str, token: &str) -> fdo::Result<()> {
        let profile = match category {
            "email" => Profile::Email,
            "clean" => Profile::Clean,
            "literal" => Profile::Literal,
            _ => return Err(fdo::Error::InvalidArgs("Unknown browser category".into())),
        };
        let context = BrowserContext::new(BrowserMessage {
            profile,
            token: token.into(),
        })
        .map_err(failed)?;
        let mut state = self.state.lock().unwrap();
        if let Some(session) = &state.latest_session
            && session
                .browser_token
                .as_deref()
                .is_some_and(|before| before != token)
        {
            session.progress.lock().unwrap().blocked = true;
        }
        state.browser = Some(context);
        Ok(())
    }
}

fn process_live(
    engine: Arc<Mutex<Engine>>,
    session: Arc<Session>,
    mut frames: mpsc::UnboundedReceiver<Vec<f32>>,
    vocabulary: &Vocabulary,
    recovery: Option<&Recovery>,
) {
    let mut engine = engine.lock().unwrap();
    // Keep PCM during this hold so a failed stream can be decoded once more in batch.
    let mut captured = Vec::new();
    let result = (|| -> Result<()> {
        let mut stream = engine.stream().context("begin live decoding")?;
        let mut decode_ms = 0;
        while let Some(samples) = frames.blocking_recv() {
            if session.cancelled.load(Ordering::Relaxed) {
                return Ok(());
            }
            captured.extend_from_slice(&samples);
            let began = Instant::now();
            let update = stream.feed(&samples).context("decode live audio")?;
            decode_ms += began.elapsed().as_millis();
            if update.committed_changed {
                publish_live(
                    &session,
                    &stream.text().committed,
                    false,
                    decode_ms,
                    vocabulary,
                    recovery,
                );
            }
        }
        if !session.cancelled.load(Ordering::Relaxed) {
            let began = Instant::now();
            stream.finalize().context("flush live audio")?;
            decode_ms += began.elapsed().as_millis();
            publish_live(
                &session,
                &stream.text().full,
                true,
                decode_ms,
                vocabulary,
                recovery,
            );
        }
        Ok(())
    })();
    if let Err(error) = result {
        eprintln!("Live decoding failed. Recovering captured audio on release ({error:#}).");
        while let Some(samples) = frames.blocking_recv() {
            if session.cancelled.load(Ordering::Relaxed) {
                return;
            }
            captured.extend_from_slice(&samples);
        }
        if session.cancelled.load(Ordering::Relaxed) {
            return;
        }
        match engine.run(&captured, Profile::Literal, vocabulary, None) {
            Ok(result) if !result.raw.is_empty() => publish_live(
                &session,
                &result.raw,
                true,
                result.asr_ms,
                vocabulary,
                recovery,
            ),
            Ok(_) => session.progress.lock().unwrap().error = Some(error),
            Err(error) => {
                eprintln!("Couldn’t recover live dictation ({error:#}).");
                session.progress.lock().unwrap().error = Some(error);
            }
        }
    }
}

fn publish_live(
    session: &Session,
    snapshot: &str,
    final_update: bool,
    asr_ms: u128,
    vocabulary: &Vocabulary,
    recovery: Option<&Recovery>,
) {
    let mut progress = session.progress.lock().unwrap();
    if session.cancelled.load(Ordering::Relaxed) {
        return;
    }
    let Some(update) = live::update(
        &progress.transcript.raw,
        &progress.transcript.text,
        snapshot,
        final_update,
        vocabulary,
    ) else {
        return;
    };
    if let Some(suffix) = update.suffix {
        progress.pending.push_str(&suffix);
    } else if !progress.offered {
        progress.pending.clone_from(&update.text);
    } else {
        // A revised final transcript stays available for recovery. Never edit text
        // that may already have been inserted while recording.
        progress.pending.clear();
        progress.blocked = true;
    }
    progress.transcript = Transcript {
        raw: update.raw,
        text: update.text,
        asr_ms,
        ..Transcript::default()
    };
    let checkpoint = recovery.map(|recovery| (recovery, progress.transcript.clone()));
    drop(progress);
    save_checkpoint(checkpoint);
}

async fn process_segments(
    engine: Arc<Mutex<Engine>>,
    session: Arc<Session>,
    mut segments: mpsc::UnboundedReceiver<Vec<f32>>,
    vocabulary: Arc<Vocabulary>,
    settings: Settings,
    cleanup_available: bool,
    recovery: Option<Recovery>,
) {
    let editor_context = if cleanup_available && session.profile != Profile::Literal {
        cleanup_context(session.pid, settings.cleanup_context).await
    } else {
        None
    };
    while let Some(samples) = segments.recv().await {
        if session.cancelled.load(Ordering::Relaxed) {
            break;
        }
        let context = editor_context
            .clone()
            .filter(|_| !session.progress.lock().unwrap().blocked);
        let engine = Arc::clone(&engine);
        let vocabulary = Arc::clone(&vocabulary);
        let profile = session.profile;
        let result = tokio::task::spawn_blocking(move || {
            engine
                .lock()
                .unwrap()
                .run(&samples, profile, &vocabulary, context.as_deref())
        })
        .await
        .context("process phrase")
        .and_then(|result| result);
        if session.cancelled.load(Ordering::Relaxed) {
            break;
        }
        let mut progress = session.progress.lock().unwrap();
        match result {
            Ok(result) if !result.raw.is_empty() => {
                eprintln!(
                    "{}: ASR {} ms, cleanup {} ms",
                    profile.name(),
                    result.asr_ms,
                    result.cleanup_ms
                );
                if settings.suggest_words && profile != Profile::Literal {
                    learned::observe(&result.text, &settings.custom_words);
                }
                append_phrase(&mut progress.pending, &result.text);
                append_phrase(&mut progress.transcript.raw, &result.raw);
                append_phrase(&mut progress.transcript.text, &result.text);
                progress.transcript.asr_ms += result.asr_ms;
                progress.transcript.cleanup_ms += result.cleanup_ms;
                progress.transcript.cleanup_fallback |= result.cleanup_fallback;
                let checkpoint = recovery
                    .as_ref()
                    .map(|recovery| (recovery, progress.transcript.clone()));
                drop(progress);
                save_checkpoint(checkpoint);
            }
            Ok(_) => (),
            Err(error) => {
                eprintln!("Couldn’t transcribe phrase ({error:#}).");
                progress.error = Some(error);
            }
        }
    }
}

fn transcript_text(transcript: &Transcript, raw: bool) -> &str {
    if raw {
        &transcript.raw
    } else {
        &transcript.text
    }
}

fn save_checkpoint(checkpoint: Option<(&Recovery, Transcript)>) {
    if let Some((recovery, transcript)) = checkpoint
        && let Err(error) = recovery.save(&transcript.raw, &transcript.text)
    {
        eprintln!("Couldn’t save dictation recovery text ({error:#}).");
    }
}

async fn cleanup_context(pid: u32, scope: CleanupContext) -> Option<String> {
    match scope {
        CleanupContext::Off => None,
        CleanupContext::LastWord => surrounding::read(pid, 80, false)
            .await?
            .split_whitespace()
            .next_back()
            .map(str::to_owned),
        CleanupContext::Nearby => surrounding::read(pid, 240, false).await,
        CleanupContext::WholeField => surrounding::read(pid, 3200, true).await,
    }
}

fn append_phrase(output: &mut String, phrase: &str) {
    let phrase = phrase.trim();
    if phrase.is_empty() {
        return;
    }
    let adjoining_han =
        output.chars().next_back().is_some_and(is_han) && phrase.chars().next().is_some_and(is_han);
    if !output.is_empty()
        && !adjoining_han
        && !output.ends_with([' ', '\n', '\t', '(', '[', '{'])
        && !output.ends_with(['。', '，', '、', '；', '：', '！', '？', '「', '『', '（'])
        && !phrase.starts_with([
            ',', '.', ';', ':', '!', '?', ')', ']', '}', '。', '，', '、', '；', '：', '！', '？',
            '」', '』', '）',
        ])
    {
        output.push(' ');
    }
    output.push_str(phrase);
}

fn is_han(char: char) -> bool {
    matches!(char, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

fn failed(error: impl std::fmt::Display) -> fdo::Error {
    fdo::Error::Failed(error.to_string())
}

pub async fn proxy(connection: &zbus::Connection) -> Result<zbus::Proxy<'_>> {
    Ok(zbus::Proxy::new(connection, NAME, PATH, NAME).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_mandarin_phrases_without_splitting_han_text() {
        let mut output = String::new();
        for phrase in ["今天說", "臺灣華語", "。", "天氣很好"] {
            append_phrase(&mut output, phrase);
        }
        assert_eq!(output, "今天說臺灣華語。天氣很好");
    }

    #[test]
    fn phrase_join_respects_spacing_and_punctuation() {
        let mut output = String::new();
        for phrase in [" First part ", "second part", ", then (", "one more", ")"] {
            append_phrase(&mut output, phrase);
        }
        assert_eq!(output, "First part second part, then (one more)");
    }

    #[test]
    fn a_revised_live_result_remains_recoverable_without_rewriting_inserted_text() {
        let session = Session {
            token: 1,
            window: 1,
            browser_token: None,
            profile: Profile::Literal,
            auto_insert: true,
            pid: 0,
            sender: String::new(),
            cancelled: AtomicBool::new(false),
            progress: Mutex::new(Progress::default()),
        };
        let vocabulary = Vocabulary::default();
        let mut state = State::default();
        publish_live(&session, "Please open", false, 1, &vocabulary, None);
        assert_eq!(
            DictationService::take_pending(&mut state, &session, 1),
            ("Please".to_owned(), true)
        );
        publish_live(&session, "Open the door.", true, 2, &vocabulary, None);
        let progress = session.progress.lock().unwrap();
        assert!(progress.pending.is_empty());
        assert!(progress.blocked);
        assert_eq!(progress.transcript.text, "Open the door.");
    }
}
