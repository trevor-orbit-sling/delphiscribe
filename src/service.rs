use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

use anyhow::{Context, Result};
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};
use zbus::{fdo, interface, message::Header};

use crate::{
    app_styles::Destination,
    audio::Recording,
    history::{self, History},
    learned, live,
    models::{Engine, Transcript},
    phrase_cleanup,
    profile::{BrowserCategory, BrowserContext, BrowserMessage, Profile},
    recovery::Recovery,
    settings::{CleanupContext, Settings},
    snippets::{self, Snippet},
    sounds::{ChimeSet, Cue, Sounds},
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
    chime_set: ChimeSet,
}

struct Session {
    token: u64,
    window: u64,
    browser_token: Option<String>,
    profile: Profile,
    auto_insert: bool,
    pid: u32,
    sender: String,
    save_history: bool,
    live_corrections: bool,
    /// The focused field at key press, captured in the background so recording
    /// starts without waiting for the accessibility tree. `None` while pending.
    field: watch::Receiver<Option<Option<surrounding::Node>>>,
    cancelled: AtomicBool,
    progress: Mutex<Progress>,
}

impl Session {
    /// Wait for the background capture of the original field. Never captures a
    /// field itself, so a later focus change cannot become the original field.
    async fn original_field(&self) -> Option<surrounding::Node> {
        wait_for_field(self.field.clone()).await
    }
}

async fn wait_for_field(
    mut field: watch::Receiver<Option<Option<surrounding::Node>>>,
) -> Option<surrounding::Node> {
    field
        .wait_for(Option::is_some)
        .await
        .ok()
        .and_then(|value| value.clone().flatten())
}

/// Capture the focused field now. The capture is bounded by the accessibility
/// query budget, so anything waiting on it waits at most about 120 ms.
fn capture_field(pid: u32) -> watch::Receiver<Option<Option<surrounding::Node>>> {
    let (sender, receiver) = watch::channel(None);
    if pid == 0 {
        sender.send_replace(Some(None));
    } else {
        tokio::spawn(async move {
            let started = Instant::now();
            let field = surrounding::focused_field(pid).await;
            eprintln!(
                "timing: original field {} in {} ms",
                if field.is_some() {
                    "captured"
                } else {
                    "unavailable"
                },
                started.elapsed().as_millis()
            );
            sender.send_replace(Some(field));
        });
    }
    receiver
}

#[derive(Default)]
struct Progress {
    pending: String,
    transcript: Transcript,
    blocked: bool,
    offered: bool,
    error: Option<anyhow::Error>,
    context_status: &'static str,
}

#[derive(Default)]
struct State {
    next_token: u64,
    operation: Operation,
    browser: Option<BrowserContext>,
    latest_session: Option<Arc<Session>>,
    last: Transcript,
    completed: String,
    sounds: Sounds,
}

pub struct DictationService {
    state: Mutex<State>,
    engine: Arc<Mutex<Engine>>,
    cleanup_available: bool,
    live: bool,
    recovery: Option<Recovery>,
    hotkey: String,
    toggle_hotkey: Option<String>,
    peripheral_hotkey: Option<String>,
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
            toggle_hotkey: settings.toggle_hotkey.clone(),
            peripheral_hotkey: settings.peripheral_hotkey.clone(),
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
            let destination = context.map_or_else(
                || Destination::for_app(app),
                |value| Destination::for_browser(value.profile),
            );
            settings.app_styles.resolve(settings.profile, destination)
        };
        let browser_token = context.map(|value| value.token.clone());
        let device = self
            .device_override
            .as_deref()
            .or(settings.device.as_deref());
        let (segments, receiver) = mpsc::unbounded_channel();
        let live_corrections = self.live && settings.live_corrections;
        let continuous = self.live && !live_corrections;
        let audio = if continuous {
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
            save_history: settings.save_history,
            live_corrections,
            field: capture_field(pid),
            cancelled: AtomicBool::new(false),
            progress: Mutex::new(Progress::default()),
        });
        let sound_volume = if settings.sounds {
            settings.sound_volume
        } else {
            0
        };
        let chime_set = settings.chime_set;
        if sound_volume > 0 {
            state.sounds.play(Cue::Start, chime_set, sound_volume);
        }
        let engine = Arc::clone(&self.engine);
        let work_session = Arc::clone(&session);
        let recovery = self.recovery.as_ref().map(Recovery::start_session);
        let worker = if continuous {
            let snippets = settings.snippets;
            tokio::task::spawn_blocking(move || {
                process_live(
                    engine,
                    work_session,
                    receiver,
                    &vocabulary,
                    &snippets,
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
            chime_set,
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

    fn destination_is_safe(&self, token: u64, window: u64) -> bool {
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

    fn owned_session(&self, token: u64, sender: &str) -> Option<Arc<Session>> {
        let session = self.state.lock().unwrap().latest_session.clone()?;
        (session.token == token
            && !sender.is_empty()
            && session.sender == sender
            && !session.cancelled.load(Ordering::Relaxed))
        .then_some(session)
    }
}

#[interface(name = "org.delphiscribe.DelphiScribe")]
impl DictationService {
    fn config(&self) -> &str {
        &self.hotkey
    }

    fn toggle_shortcut(&self) -> &str {
        self.toggle_hotkey.as_deref().unwrap_or_default()
    }

    fn peripheral_shortcut(&self) -> &str {
        self.peripheral_hotkey.as_deref().unwrap_or_default()
    }

    fn start(&self, app: &str, window: u64) -> fdo::Result<(u64, String)> {
        self.start_recording(app, window, 0, "").map_err(failed)
    }

    /// Start recording and reply at once. The original field is captured in the
    /// background; checks that need it wait for that capture.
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

    /// Reply once the original field capture has finished, with whether a field
    /// was found. The extension only allows resuming after a focus change if
    /// focus stayed put until this point.
    async fn field_captured(&self, token: u64, #[zbus(header)] header: Header<'_>) -> bool {
        let sender = header
            .sender()
            .map(|name| name.as_str())
            .unwrap_or_default();
        let Some(session) = self.owned_session(token, sender) else {
            return false;
        };
        session.original_field().await.is_some()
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
        let started = Instant::now();
        let safe = self.destination_is_safe(token, window);
        eprintln!(
            "timing: destination check {} in {} µs",
            if safe { "passed" } else { "failed" },
            started.elapsed().as_micros()
        );
        safe
    }

    async fn verify_original_field(
        &self,
        token: u64,
        window: u64,
        #[zbus(header)] header: Header<'_>,
    ) -> bool {
        let sender = header
            .sender()
            .map(|name| name.as_str())
            .unwrap_or_default();
        let Some(session) = self.owned_session(token, sender) else {
            return false;
        };
        let started = Instant::now();
        let Some(field) = session.original_field().await else {
            return false;
        };
        let verified = window == session.window
            && surrounding::focused_field(session.pid).await.as_ref() == Some(&field)
            && self.destination_is_safe(token, window);
        eprintln!(
            "timing: original field check {} in {} ms",
            if verified { "passed" } else { "failed" },
            started.elapsed().as_millis()
        );
        verified
    }

    fn session_transcript(&self, token: u64, #[zbus(header)] header: Header<'_>) -> String {
        let sender = header
            .sender()
            .map(|name| name.as_str())
            .unwrap_or_default();
        self.owned_session(token, sender)
            .map_or_else(String::new, |session| {
                session.progress.lock().unwrap().transcript.text.clone()
            })
    }

    fn text_context_status(&self, token: u64, #[zbus(header)] header: Header<'_>) -> &str {
        let sender = header
            .sender()
            .map(|name| name.as_str())
            .unwrap_or_default();
        self.owned_session(token, sender).map_or("", |session| {
            session.progress.lock().unwrap().context_status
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
        let started = Instant::now();
        let field = session.original_field().await;
        let result = match surrounding::read(pid, 4, false, field.as_ref()).await {
            Some(text) if available() => (text, true),
            _ => (String::new(), false),
        };
        eprintln!(
            "timing: preceding text {} in {} ms",
            if result.1 { "read" } else { "unavailable" },
            started.elapsed().as_millis()
        );
        result
    }

    async fn finish(&self, token: u64, window: u64) -> fdo::Result<(String, bool)> {
        let received = Instant::now();
        eprintln!("timing: Finish received");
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
            chime_set,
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
                .play(Cue::Stop, chime_set, sound_volume);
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
        eprintln!(
            "timing: transcription done {} ms after Finish received",
            received.elapsed().as_millis()
        );
        let (result, entry) = {
            let mut state = self.state.lock().unwrap();
            state.operation = Operation::Idle;
            if session.cancelled.load(Ordering::Relaxed) {
                return Ok((String::new(), false));
            }
            let result = Self::take_pending(&mut state, &session, window);
            let progress = session.progress.lock().unwrap();
            let transcript = &progress.transcript;
            if transcript.raw.is_empty() {
                if let Some(error) = capture_error.as_ref().or(progress.error.as_ref()) {
                    return Err(failed(error));
                }
                if let Some(error) = worker_error {
                    return Err(failed(error));
                }
                (result, None)
            } else {
                if let Some(error) = capture_error {
                    eprintln!("Microphone capture ended early ({error:#}).");
                }
                state.last = transcript.clone();
                state.completed.clone_from(&transcript.text);
                let entry = session
                    .save_history
                    .then(|| history::Entry::new(transcript.raw.clone(), transcript.text.clone()));
                (result, entry)
            }
        };
        if let Some(entry) = entry {
            // History is not needed to insert the text, so save it after replying.
            tokio::spawn(async move {
                let saved = tokio::task::spawn_blocking(|| History::new()?.save_if_enabled(entry))
                    .await
                    .context("Run history checkpoint")
                    .and_then(|result| result);
                if let Err(error) = saved {
                    eprintln!("Couldn’t save dictation history ({error:#}).");
                }
            });
        }
        eprintln!(
            "timing: Finish returned {} chars (safe: {}) {} ms after it was received",
            result.0.chars().count(),
            result.1,
            received.elapsed().as_millis()
        );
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

    async fn completed_text(&self) -> fdo::Result<String> {
        let completed = self.state.lock().unwrap().completed.clone();
        if !completed.is_empty() {
            return Ok(completed);
        }
        tokio::task::spawn_blocking(|| -> Result<String> {
            Ok(History::new()?
                .read()?
                .into_iter()
                .next()
                .map_or_else(String::new, |entry| entry.formatted))
        })
        .await
        .map_err(failed)?
        .map_err(failed)
    }

    fn browser_context(&self, category: &str, token: &str) -> fdo::Result<()> {
        let Some(profile) = BrowserCategory::parse(category) else {
            return Err(fdo::Error::InvalidArgs("Unknown browser category".into()));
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
    snippets: &[Snippet],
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
                    snippets,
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
                snippets,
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
                snippets,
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
    snippets: &[Snippet],
    recovery: Option<&Recovery>,
) {
    let mut progress = session.progress.lock().unwrap();
    if session.cancelled.load(Ordering::Relaxed) {
        return;
    }
    let Some(mut update) = live::update(
        &progress.transcript.raw,
        &progress.transcript.text,
        snapshot,
        final_update,
        vocabulary,
    ) else {
        return;
    };
    // Nothing has reached the window yet, so the whole dictation can still be a cue.
    let untouched = !progress.offered && !progress.blocked;
    if untouched && !final_update && progress.transcript.raw.is_empty() {
        if snippets::could_become_cue(snippets, &update.text) {
            // Hold these words. The next update will publish them in full.
            return;
        }
    } else if untouched
        && final_update
        && let Some(expansion) = snippet_for(snippets, &update.raw, vocabulary)
    {
        update.text = expansion;
        update.suffix = None;
    }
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
    let snippets: Arc<[Snippet]> = settings.snippets.clone().into();
    let requested = cleanup_available
        && session.profile != Profile::Literal
        && settings.cleanup_context != CleanupContext::Off;
    let editor_context = if requested {
        match session.original_field().await {
            Some(field) => cleanup_context(session.pid, settings.cleanup_context, &field).await,
            None => None,
        }
    } else {
        None
    };
    session.progress.lock().unwrap().context_status = if !requested {
        "skipped"
    } else if editor_context.is_some() {
        "available"
    } else {
        "unavailable"
    };
    while let Some(samples) = segments.recv().await {
        if session.cancelled.load(Ordering::Relaxed) {
            break;
        }
        let context = editor_context
            .clone()
            .filter(|_| !session.progress.lock().unwrap().blocked);
        let engine = Arc::clone(&engine);
        let phrase_vocabulary = Arc::clone(&vocabulary);
        let phrase_snippets = Arc::clone(&snippets);
        let profile = session.profile;
        let result = tokio::task::spawn_blocking(move || {
            engine.lock().unwrap().run_unless(
                &samples,
                profile,
                &phrase_vocabulary,
                context.as_deref(),
                |raw| snippet_for(&phrase_snippets, raw, &phrase_vocabulary).is_some(),
            )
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
                let accepted = accept_phrase(
                    &mut progress,
                    result,
                    &snippets,
                    &vocabulary,
                    session.live_corrections,
                );
                if let Some(text) = accepted
                    && settings.suggest_words
                    && profile != Profile::Literal
                {
                    learned::observe(&text, &settings.custom_words);
                }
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

/// The saved expansion when the heard phrase, before or after preferred
/// spellings, is exactly an enabled cue.
fn snippet_for(snippets: &[Snippet], raw: &str, vocabulary: &Vocabulary) -> Option<String> {
    if snippets.is_empty() {
        return None;
    }
    snippets::expansion(snippets, raw)
        .or_else(|| snippets::expansion(snippets, &vocabulary.apply(raw)))
        .map(str::to_owned)
}

/// Adds one transcribed phrase to the session. A snippet replaces the phrase
/// with its exact expansion. Returns the dictated text when no snippet applied.
fn accept_phrase(
    progress: &mut Progress,
    mut result: Transcript,
    snippets: &[Snippet],
    vocabulary: &Vocabulary,
    live_corrections: bool,
) -> Option<String> {
    let dictated = if let Some(expansion) = snippet_for(snippets, &result.raw, vocabulary) {
        snippets::append_expansion(&mut progress.pending, &expansion);
        snippets::append_expansion(&mut progress.transcript.text, &expansion);
        None
    } else {
        if live_corrections {
            let phrase = phrase_cleanup::correct(&result.raw);
            result.text = vocabulary.apply(&phrase);
        }
        append_phrase(&mut progress.pending, &result.text);
        append_phrase(&mut progress.transcript.text, &result.text);
        Some(result.text)
    };
    append_phrase(&mut progress.transcript.raw, &result.raw);
    progress.transcript.asr_ms += result.asr_ms;
    progress.transcript.cleanup_ms += result.cleanup_ms;
    progress.transcript.cleanup_fallback |= result.cleanup_fallback;
    dictated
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

async fn cleanup_context(
    pid: u32,
    scope: CleanupContext,
    field: &surrounding::Node,
) -> Option<String> {
    match scope {
        CleanupContext::Off => None,
        CleanupContext::LastWord => surrounding::read(pid, 80, false, Some(field))
            .await?
            .split_whitespace()
            .next_back()
            .map(str::to_owned),
        CleanupContext::Nearby => surrounding::read(pid, 240, false, Some(field)).await,
        CleanupContext::WholeField => surrounding::read(pid, 3200, true, Some(field)).await,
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
            save_history: false,
            live_corrections: false,
            field: capture_field(0),
            cancelled: AtomicBool::new(false),
            progress: Mutex::new(Progress::default()),
        };
        let vocabulary = Vocabulary::default();
        let mut state = State::default();
        publish_live(&session, "Please open", false, 1, &vocabulary, &[], None);
        assert_eq!(
            DictationService::take_pending(&mut state, &session, 1),
            ("Please".to_owned(), true)
        );
        publish_live(&session, "Open the door.", true, 2, &vocabulary, &[], None);
        let progress = session.progress.lock().unwrap();
        assert!(progress.pending.is_empty());
        assert!(progress.blocked);
        assert_eq!(progress.transcript.text, "Open the door.");
    }

    fn node(path: &str) -> surrounding::Node {
        (":1.42".to_owned(), path.try_into().unwrap())
    }

    #[tokio::test]
    async fn checks_wait_for_the_background_field_capture() {
        let (sender, receiver) = watch::channel(None);
        let check = tokio::spawn(wait_for_field(receiver.clone()));
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        assert!(
            !check.is_finished(),
            "a check must not decide before the capture"
        );
        sender.send_replace(Some(Some(node("/field/original"))));
        drop(sender);
        assert_eq!(check.await.unwrap(), Some(node("/field/original")));
        // Later checks still see the captured field after the capture task ends.
        assert_eq!(
            wait_for_field(receiver).await,
            Some(node("/field/original"))
        );
    }

    #[tokio::test]
    async fn a_failed_capture_leaves_no_original_field() {
        let (sender, receiver) = watch::channel(None);
        drop(sender);
        assert_eq!(wait_for_field(receiver).await, None);
        assert_eq!(wait_for_field(capture_field(0)).await, None);
    }

    const SIGN_OFF: &str = "Kind regards,\n\tTrevor\n";

    fn sign_off() -> Vec<Snippet> {
        vec![Snippet {
            cue: "sign off".into(),
            expansion: SIGN_OFF.into(),
            enabled: true,
        }]
    }

    fn live_session() -> Session {
        Session {
            token: 1,
            window: 1,
            browser_token: None,
            profile: Profile::Literal,
            auto_insert: true,
            pid: 0,
            sender: String::new(),
            save_history: false,
            live_corrections: false,
            field: capture_field(0),
            cancelled: AtomicBool::new(false),
            progress: Mutex::new(Progress::default()),
        }
    }

    fn phrase(raw: &str, text: &str) -> Transcript {
        Transcript {
            raw: raw.into(),
            text: text.into(),
            asr_ms: 5,
            cleanup_ms: 7,
            cleanup_fallback: false,
        }
    }

    #[test]
    fn a_snippet_phrase_inserts_the_exact_expansion_instead_of_cleaned_text() {
        let vocabulary = Vocabulary::default();
        let mut progress = Progress::default();
        let dictated = accept_phrase(
            &mut progress,
            phrase("Thanks for the update.", "Thanks for the update!"),
            &sign_off(),
            &vocabulary,
            false,
        );
        assert_eq!(dictated.as_deref(), Some("Thanks for the update!"));
        // A cleanup model could have rewritten the cue. The expansion ignores it.
        let dictated = accept_phrase(
            &mut progress,
            phrase("Sign off.", "Sign-off."),
            &sign_off(),
            &vocabulary,
            false,
        );
        assert_eq!(dictated, None);
        let expected = format!("Thanks for the update! {SIGN_OFF}");
        assert_eq!(progress.pending, expected);
        assert_eq!(progress.transcript.text, expected);
        assert_eq!(progress.transcript.raw, "Thanks for the update. Sign off.");

        let mut alone = Progress::default();
        accept_phrase(
            &mut alone,
            phrase("sign off", "sign off"),
            &sign_off(),
            &vocabulary,
            true,
        );
        assert_eq!(alone.pending.as_bytes(), SIGN_OFF.as_bytes());
    }

    #[test]
    fn a_cue_inside_a_longer_phrase_is_dictated_normally() {
        let vocabulary = Vocabulary::default();
        let mut progress = Progress::default();
        let dictated = accept_phrase(
            &mut progress,
            phrase("Please sign off on this.", "Please sign off on this."),
            &sign_off(),
            &vocabulary,
            false,
        );
        assert_eq!(dictated.as_deref(), Some("Please sign off on this."));
        assert_eq!(progress.pending, "Please sign off on this.");
    }

    #[test]
    fn a_cue_matches_after_preferred_spellings() -> Result<()> {
        let vocabulary = Vocabulary::new(&[crate::settings::CustomWord {
            word: "DelphiScribe".into(),
            heard_as: Some("Delphi Scribe".into()),
        }])?;
        let snippets = vec![Snippet {
            cue: "DelphiScribe link".into(),
            expansion: "https://example.com/delphiscribe".into(),
            enabled: true,
        }];
        assert_eq!(
            snippet_for(&snippets, "Delphi Scribe link.", &vocabulary).as_deref(),
            Some("https://example.com/delphiscribe")
        );
        Ok(())
    }

    #[test]
    fn live_dictation_holds_a_possible_cue_and_inserts_the_expansion() {
        let session = live_session();
        let vocabulary = Vocabulary::default();
        let snippets = sign_off();
        let mut state = State::default();
        publish_live(&session, "Sign of", false, 1, &vocabulary, &snippets, None);
        assert_eq!(
            DictationService::take_pending(&mut state, &session, 1),
            (String::new(), true)
        );
        publish_live(&session, "Sign off.", true, 2, &vocabulary, &snippets, None);
        assert_eq!(
            DictationService::take_pending(&mut state, &session, 1),
            (SIGN_OFF.to_owned(), true)
        );
        assert_eq!(session.progress.lock().unwrap().transcript.raw, "Sign off.");
    }

    #[test]
    fn live_dictation_releases_held_words_once_they_are_not_a_cue() {
        let session = live_session();
        let vocabulary = Vocabulary::default();
        let snippets = sign_off();
        let mut state = State::default();
        publish_live(&session, "Sign th", false, 1, &vocabulary, &snippets, None);
        assert_eq!(
            DictationService::take_pending(&mut state, &session, 1).0,
            ""
        );
        publish_live(
            &session,
            "Sign the for",
            false,
            2,
            &vocabulary,
            &snippets,
            None,
        );
        assert_eq!(
            DictationService::take_pending(&mut state, &session, 1).0,
            "Sign the"
        );
        // Once text is in the window, a final cue is dictated as spoken.
        publish_live(
            &session,
            "Sign the form. Sign off.",
            true,
            3,
            &vocabulary,
            &snippets,
            None,
        );
        assert_eq!(
            DictationService::take_pending(&mut state, &session, 1).0,
            " form. Sign off."
        );
    }
}
