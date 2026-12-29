//! What happens between pressing a shortcut and the text appearing, or the voice reading.

use crate::audio::{MicEvent, MAX_SECONDS};
use crate::documents::WriteTarget;
use crate::history::{count_words, now_ms, Entry, Kind, Progress};
use crate::pill;
use crate::recordings::{loudest, Meta, Writer};
use crate::secrets;
use crate::settings::KeepHistory;
use crate::shortcuts::sync_escape;
use crate::state::{AppState, Live, Mode, Session, Typed, MIN_SECONDS, SILENT};
use crate::system::{self, FrontWindow};
use crate::tray;
use serde::Serialize;
use std::sync::Arc;
use std::time::{Duration, Instant};
use talkam_core::{
    command, dictate, encode_wav, pcm_bytes, read_aloud, style_for_app, transcribe_live, CommandInput, DictationInput, DocumentChange,
    DocumentInput, Error, Model, Plotweaver, Style, Transcript, WriteIn, SAMPLE_RATE,
};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc::error::TrySendError;

/// A tap shorter than this starts hands-free mode instead of hold-to-talk.
const TAP: Duration = Duration::from_millis(350);
const PUMP_EVERY: Duration = Duration::from_millis(50);
/// How long to wait for the live transcript after letting go before transcribing the recording instead.
const LIVE_WAIT: Duration = Duration::from_secs(20);
/// Sound waiting to go out on a slow connection. Past this the live words give up and the
/// recording is transcribed instead.
const LIVE_BACKLOG: usize = 1200;
/// Warn this long before the recording reaches its limit.
const WARN_BEFORE: Duration = Duration::from_secs(60);
/// How long the microphone can send nothing before the pill says so.
const SILENCE_WARNING: Duration = Duration::from_secs(2);
/// Quieter than any room: the microphone is muted or not allowed.
const MUTED: f32 = 0.0008;
/// Quieter than any voice near the microphone.
const NO_VOICE: f32 = 0.004;
/// Cancelling a recording longer than this keeps it in the history, in case Esc was a mistake.
const WORTH_KEEPING: f64 = 10.0;
const MESSAGE_TIME: Duration = Duration::from_millis(6000);

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub state: &'static str,
    pub mode: Mode,
    pub hands_free: bool,
    pub message: Option<String>,
}

/// Something that stopped a dictation from being written.
#[derive(Debug, Clone)]
struct Problem {
    message: String,
    /// It will pass by itself: no internet, or a busy service.
    temporary: bool,
    offline: bool,
    nothing_heard: bool,
}

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        Self {
            message: error.to_string(),
            temporary: error.is_temporary(),
            offline: error.is_offline(),
            nothing_heard: error == Error::NothingHeard,
        }
    }
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        Self { message, temporary: false, offline: false, nothing_heard: false }
    }
}

fn emit(app: &AppHandle, state: &'static str, mode: Mode, hands_free: bool, message: Option<String>) {
    let _ = app.emit("status", Status { state, mode, hands_free, message });
}

/// A line above the pill while it is listening, such as a microphone that hears nothing.
fn warn(app: &AppHandle, message: Option<String>) {
    let _ = app.emit_to("overlay", "warning", message);
}

fn write_status(app: &AppHandle, target: Option<WriteTarget>, status: &'static str) {
    if target.is_some() {
        let _ = app.emit_to("main", "write-status", status);
    }
}

/// Shows a message in the pill for a few seconds. `state` is "error" or "notice".
fn say(app: &AppHandle, state: &'static str, mode: Mode, message: String) {
    emit(app, state, mode, false, Some(message));
    pill::show(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(MESSAGE_TIME).await;
        if matches!(*app.state::<AppState>().session.lock().unwrap(), Session::Idle) {
            pill::hide(&app);
        }
    });
}

fn fail(app: &AppHandle, mode: Mode, message: String) {
    say(app, "error", mode, message);
}

fn plotweaver() -> Result<Plotweaver, Error> {
    Plotweaver::new(secrets::get(secrets::PLOTWEAVER).unwrap_or_default())
}

/// The window in front, or a message in the pill when Talk Am is turned off there.
fn allowed_window(app: &AppHandle, mode: Mode) -> Result<Option<FrontWindow>, ()> {
    let window = system::front_window_with_title();
    match &window {
        Some(front) if front.is_blocked(&app.state::<AppState>().settings().blocked_apps) => {
            let place = front.app().unwrap_or_else(|| "this app".into());
            say(app, "notice", mode, format!("You turned Talk Am off in {place}. Change it in Settings, under Privacy."));
            Err(())
        }
        _ => Ok(window),
    }
}

/// Writes in this language from now on, and in the dictation being spoken too.
pub fn write_in(app: &AppHandle, language: WriteIn) {
    let state = app.state::<AppState>();
    if let Session::Recording { meta, target: None, .. } = &mut *state.session.lock().unwrap() {
        meta.write_in = language;
        let _ = state.recordings.save_meta(meta);
    }
    let mut settings = state.settings();
    settings.write_in = language;
    if state.save_settings(settings.clone()).is_ok() {
        let _ = app.emit("settings", settings);
    }
    tray::refresh(app);
}

pub fn pressed(app: &AppHandle, mode: Mode) {
    if mode == Mode::Read {
        return read_pressed(app);
    }
    let state = app.state::<AppState>();
    let session = state.session.lock().unwrap();
    match &*session {
        Session::Idle => {
            drop(session);
            start(app, mode, false, if mode == Mode::Dictate { writing_here(app) } else { None });
        }
        Session::Recording { hands_free: true, mode: current, .. } if *current == mode => {
            drop(session);
            finish(app);
        }
        _ => {}
    }
}

/// The Write space's open document, when the Talk Am window is the one in front.
fn writing_here(app: &AppHandle) -> Option<WriteTarget> {
    let focused = app.get_webview_window("main").and_then(|w| w.is_focused().ok()).unwrap_or(false);
    if !focused {
        return None;
    }
    *app.state::<AppState>().write_target.lock().unwrap()
}

/// The Talk button in the Write space: starts listening hands-free, or finishes.
pub fn write_talk(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let session = state.session.lock().unwrap();
    match &*session {
        Session::Idle => {
            drop(session);
            let target = (*state.write_target.lock().unwrap()).ok_or("Open a document first.")?;
            start(app, Mode::Dictate, true, Some(target));
        }
        Session::Recording { target: Some(_), .. } => {
            drop(session);
            finish(app);
        }
        _ => return Err("Talk Am is busy with another dictation.".into()),
    }
    Ok(())
}

fn start(app: &AppHandle, mode: Mode, hands_free: bool, target: Option<WriteTarget>) {
    let state = app.state::<AppState>();
    if target.is_none() && !system::can_type() {
        system::ask_to_type();
        fail(app, mode, "Allow Talk Am under Accessibility in System Settings, then try again.".into());
        return;
    }
    let settings = state.settings();
    let window = match target {
        Some(_) => None,
        None => match allowed_window(app, mode) {
            Ok(window) => window,
            Err(()) => return,
        },
    };
    let microphone = match state.recorder.start(settings.microphones.clone()) {
        Ok(name) => name,
        Err(message) => return fail(app, mode, message),
    };
    let id = state.next_id();
    let meta = Meta {
        id,
        mode,
        app: if target.is_some() { Some("Write".into()) } else { window.as_ref().and_then(FrontWindow::app) },
        write_in: target.map_or(settings.write_in, |t| t.write_in),
        target,
        selection: None,
    };
    let writer = state.recordings.start(&meta);
    *state.last_talk.lock().unwrap() = Instant::now();
    *state.session.lock().unwrap() = Session::Recording { mode, started: Instant::now(), hands_free, window, id, meta, target };
    sync_escape(app);
    start_live(app);
    warn(app, writer.is_err().then(|| "Your disk may be full, so this recording can't be saved while you talk.".into()));
    // The pill offers the language only where it applies: a document has its own.
    let _ = app.emit_to("overlay", "language", (mode == Mode::Dictate && target.is_none()).then_some(settings.write_in));
    emit(app, "listening", mode, hands_free, None);
    write_status(app, target, "listening");
    pill::show(app);
    pump(app.clone(), id, writer.ok(), microphone);
}

pub fn released(app: &AppHandle, mode: Mode) {
    let state = app.state::<AppState>();
    let mut session = state.session.lock().unwrap();
    if let Session::Recording { mode: current, started, hands_free, .. } = &mut *session {
        if *current != mode || *hands_free {
            return;
        }
        if started.elapsed() < TAP {
            *hands_free = true;
            drop(session);
            emit(app, "listening", mode, true, None);
        } else {
            drop(session);
            finish(app);
        }
    }
}

/// Drops the recording without a word, as when a held key turns out to be part of a key combination.
pub fn cancel(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (mode, id) = {
        let mut session = state.session.lock().unwrap();
        let Session::Recording { mode, id, hands_free: false, target: None, .. } = &*session else { return };
        let found = (*mode, *id);
        *session = Session::Idle;
        found
    };
    stop_listening(app);
    state.recordings.delete(id);
    end(app, mode, None);
}

/// Esc: stops listening, writing or reading, and types nothing.
pub fn dismiss(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (id, mode, target, recording) = {
        let mut session = state.session.lock().unwrap();
        let found = match &*session {
            Session::Idle => return,
            Session::Reading { .. } => (0, Mode::Read, None, false),
            Session::Recording { id, mode, target, .. } => (*id, *mode, *target, true),
            Session::Working { id, mode, target, .. } => (*id, *mode, *target, false),
        };
        *session = Session::Idle;
        found
    };
    if mode == Mode::Read {
        state.player.stop();
        return end(app, mode, None);
    }
    if recording {
        let samples = stop_listening(app);
        if samples.len() as f64 / SAMPLE_RATE as f64 >= WORTH_KEEPING {
            let _ = state.recordings.complete(id, &samples);
        }
    }
    if let Some(worker) = state.worker.lock().unwrap().take() {
        worker.abort();
    }
    let seconds = state.recordings.seconds(id);
    if seconds >= WORTH_KEEPING && state.recordings.samples(id).is_some_and(|s| loudest(&s) >= SILENT) {
        keep(app, id, seconds, Progress::Cancelled, "You cancelled this one.".into());
        end(app, mode, target);
        say(app, "notice", mode, "Cancelled. The recording is in History if you need it.".into());
    } else {
        state.recordings.delete(id);
        end(app, mode, target);
    }
}

/// Turns the microphone and the live transcription off, and returns the recording.
fn stop_listening(app: &AppHandle) -> Vec<i16> {
    let state = app.state::<AppState>();
    let samples = state.recorder.stop();
    if let Some(live) = state.live.lock().unwrap().take() {
        live.task.abort();
    }
    samples
}

/// Puts the pill away once nothing is happening.
fn end(app: &AppHandle, mode: Mode, target: Option<WriteTarget>) {
    sync_escape(app);
    emit(app, "idle", mode, false, None);
    write_status(app, target, "idle");
    pill::hide(app);
}

/// Opens a live transcription when it is turned on, so words show up while the person talks.
fn start_live(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let Ok(plotweaver) = plotweaver() else { return };
    // Live words keep a connection open and send sound uncompressed.
    if !settings.live_words || settings.data_saver {
        return;
    }
    let (audio, receiver) = tokio::sync::mpsc::channel::<Vec<u8>>(LIVE_BACKLOG);
    let overlay = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        transcribe_live(&plotweaver, &settings.dictionary(), receiver, move |text| {
            let _ = overlay.emit_to("overlay", "live", text.display());
        })
        .await
    });
    *state.live.lock().unwrap() = Some(Live { audio, task });
}

/// What the pill warns about while it listens.
struct Watch {
    /// The loudest moment so far.
    loudest: f32,
    /// When the microphone last sent any sound at all.
    sound_at: Instant,
    showing: bool,
}

impl Watch {
    fn new() -> Self {
        Self { loudest: 0.0, sound_at: Instant::now(), showing: false }
    }

    /// Takes the latest peak and says whether the warning should now be on, when that changes.
    fn hear(&mut self, peak: f32, elapsed: Duration) -> Option<bool> {
        self.loudest = self.loudest.max(peak);
        if peak > MUTED {
            self.sound_at = Instant::now();
        }
        let muted = self.sound_at.elapsed() >= SILENCE_WARNING;
        let silent = muted || (elapsed >= SILENCE_WARNING && self.loudest < NO_VOICE);
        (silent != self.showing).then(|| {
            self.showing = silent;
            silent
        })
    }
}

/// While this recording lasts, on its own thread so nothing else can hold it up: saves new
/// sound to disk, feeds it to the live transcription, sends the level to the overlay, watches
/// the microphone and stops at the time limit.
fn pump(app: AppHandle, id: u64, mut writer: Option<Writer>, mut microphone: String) {
    let run = move || {
        let state = app.state::<AppState>();
        let started = Instant::now();
        let limit = Duration::from_secs(MAX_SECONDS);
        let mut seen = 0usize;
        let mut watch = Watch::new();
        let mut warned = false;
        let mut clear_at: Option<Instant> = None;
        loop {
            std::thread::sleep(PUMP_EVERY);
            let current = matches!(&*state.session.lock().unwrap(), Session::Recording { id: active, .. } if *active == id);
            if !current {
                break;
            }
            let _ = app.emit_to("overlay", "level", state.recorder.level());

            let fresh = state.recorder.new_samples(&mut seen);
            if !fresh.is_empty() {
                if writer.as_mut().is_some_and(|w| w.add(&fresh).is_err()) {
                    writer = None;
                    warn(&app, Some("Your disk may be full, so this recording can't be saved while you talk.".into()));
                }
                let mut live = state.live.lock().unwrap();
                let sent = live.as_ref().map(|live| live.audio.try_send(pcm_bytes(&fresh)));
                if let Some(Err(TrySendError::Full(_) | TrySendError::Closed(_))) = sent {
                    // The words would have a hole in them. The recording has everything.
                    if let Some(live) = live.take() {
                        live.task.abort();
                    }
                }
            }

            match state.recorder.take_event() {
                Some(MicEvent::Switched(name)) => {
                    warn(&app, Some(format!("Your microphone was unplugged. Now using {name}.")));
                    microphone = name;
                    watch = Watch::new();
                    clear_at = Some(Instant::now() + MESSAGE_TIME);
                }
                Some(MicEvent::Lost) => {
                    warn(&app, Some("Your microphone was unplugged. Writing what I heard.".into()));
                    finish(&app);
                    break;
                }
                None => match watch.hear(state.recorder.take_peak(), started.elapsed()) {
                    Some(true) => warn(&app, Some(format!("I can't hear you. Is {microphone} muted?"))),
                    Some(false) => warn(&app, None),
                    None => {}
                },
            }

            if clear_at.is_some_and(|at| Instant::now() >= at) {
                clear_at = None;
                if !watch.showing {
                    warn(&app, None);
                }
            }
            if !warned && started.elapsed() + WARN_BEFORE >= limit {
                warned = true;
                warn(&app, Some("1 minute left in this recording.".into()));
            }
            if started.elapsed() >= limit {
                finish(&app);
                break;
            }
        }
    };
    std::thread::Builder::new().name("talk-am-recording".into()).spawn(run).ok();
}

pub fn finish(app: &AppHandle) {
    let state = app.state::<AppState>();
    let (mode, window, id, target, meta) = {
        let mut session = state.session.lock().unwrap();
        let Session::Recording { mode, window, id, target, meta, .. } = &*session else { return };
        let found = (*mode, window.clone(), *id, *target, meta.clone());
        *session = Session::Working { id: found.2, mode: found.0, target: found.3, window: found.1.clone() };
        found
    };
    let samples = state.recorder.stop();
    let live = state.live.lock().unwrap().take();
    let seconds = samples.len() as f64 / SAMPLE_RATE as f64;
    let drop_it = |message: Option<String>| {
        if let Some(live) = &live {
            live.task.abort();
        }
        *state.session.lock().unwrap() = Session::Idle;
        state.recordings.delete(id);
        end(app, mode, target);
        if let Some(message) = message {
            fail(app, mode, message);
        }
    };
    if seconds < MIN_SECONDS {
        return drop_it(None);
    }
    if loudest(&samples) < NO_VOICE {
        return drop_it(Some("I heard nothing. Check that your microphone isn't muted.".into()));
    }
    emit(app, "writing", mode, false, None);
    write_status(app, target, "writing");

    let handle = app.clone();
    let worker = tauri::async_runtime::spawn(async move {
        let app = handle;
        let samples = Arc::new(samples);
        let (saving, sound) = (app.clone(), samples.clone());
        let _ = tauri::async_runtime::spawn_blocking(move || saving.state::<AppState>().recordings.complete(id, &sound)).await;
        let heard = match live {
            Some(Live { audio, task }) => {
                drop(audio);
                match tokio::time::timeout(LIVE_WAIT, task).await {
                    Ok(Ok(Ok(transcript))) if !transcript.text.is_empty() => Some(transcript),
                    _ => None,
                }
            }
            None => None,
        };
        let state = app.state::<AppState>();
        let result = write_new(&app, meta, window, &samples, heard).await;
        {
            // Esc may have been pressed at the last moment. Then this dictation is over already.
            let mut session = state.session.lock().unwrap();
            if !matches!(*session, Session::Working { id: active, .. } if active == id) {
                return;
            }
            *session = Session::Idle;
        }
        state.worker.lock().unwrap().take();
        end(&app, mode, target);
        match result {
            Ok((written, notice)) => {
                *state.last_talk.lock().unwrap() = Instant::now();
                let kept = state.settings().keep_recordings;
                if !kept {
                    state.recordings.delete(id);
                }
                remember(&app, Entry { at: now_ms(), seconds, recording: kept.then_some(id), ..written }, notice.is_some());
                if let Some(message) = notice {
                    say(&app, "notice", mode, message);
                }
            }
            Err(problem) if problem.nothing_heard && seconds < WORTH_KEEPING => {
                state.recordings.delete(id);
                write_status(&app, target, "error");
                fail(&app, mode, problem.message);
            }
            Err(problem) => {
                let progress = if problem.temporary { Progress::Waiting } else { Progress::Failed };
                keep(&app, id, seconds, progress, problem.message.clone());
                write_status(&app, target, "error");
                let message = match (problem.offline, problem.temporary) {
                    (true, _) => "Saved. I'll write it when you're back online.".into(),
                    (_, true) => format!("{} It's saved, and I'll try again.", problem.message),
                    _ => format!("{} Your recording is saved in History.", problem.message),
                };
                say(&app, if problem.temporary { "notice" } else { "error" }, mode, message);
            }
        }
    });
    // The task may already be done, but aborting a finished task does nothing.
    *state.worker.lock().unwrap() = Some(worker);
}

fn model(settings: &crate::settings::Settings) -> Model {
    let key = secrets::get(&secrets::model_key_name(&settings.provider)).unwrap_or_default();
    Model::from_settings(&settings.provider, &key, &settings.model, &settings.base_url)
}

/// Writes a dictation that was just spoken and puts it where the person was talking. Returns
/// its history entry, and a message when the text could not go there.
async fn write_new(
    app: &AppHandle,
    mut meta: Meta,
    window: Option<FrontWindow>,
    samples: &[i16],
    heard: Option<Transcript>,
) -> Result<(Entry, Option<String>), Problem> {
    let state = app.state::<AppState>();
    if meta.mode == Mode::Command {
        if !system::still_in_front(window.as_ref()) {
            return Err("You changed windows, so I couldn't read the selected text.".to_string().into());
        }
        let handle = app.clone();
        meta.selection = tauri::async_runtime::spawn_blocking(move || system::selected_text(&handle))
            .await
            .map_err(|_| "Could not read the selected text.".to_string())??;
        let _ = state.recordings.save_meta(&meta);
    }
    let entry = write(app, &meta, samples, heard).await?;
    if meta.target.is_some() {
        return Ok((entry, None));
    }
    let notice = put(app, window.clone(), &entry).await;
    if notice.is_none() && entry.kind == Kind::Dictation {
        *state.typed.lock().unwrap() = Some(Typed { window, clean: entry.text.clone(), exact: entry.heard.clone(), showing_exact: false });
    }
    Ok((entry, notice))
}

/// Types the text where the person was. Returns a message when it could not go there. The
/// text exists either way, so that is never a lost dictation.
async fn put(app: &AppHandle, window: Option<FrontWindow>, entry: &Entry) -> Option<String> {
    let state = app.state::<AppState>();
    *state.typed.lock().unwrap() = None;
    let (handle, text, html) = (app.clone(), entry.text.clone(), entry.html.clone());
    tauri::async_runtime::spawn_blocking(move || {
        if system::still_in_front(window.as_ref()) {
            system::paste(&handle, &text, html.as_deref()).map(|()| None)
        } else {
            system::copy(&text).map(|()| Some("You changed windows, so I copied the text. Paste it where you want it.".to_string()))
        }
    })
    .await
    .map_err(|_| "Could not type the text.".to_string())
    .and_then(|result| result)
    .unwrap_or_else(|message| Some(format!("{message} The text is in History.")))
}

/// Turns a recording into text. Speech for a document goes into it here; other text is the
/// caller's to place.
async fn write(app: &AppHandle, meta: &Meta, samples: &[i16], heard: Option<Transcript>) -> Result<Entry, Problem> {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let plotweaver = plotweaver()?.saving_data(settings.data_saver);
    let model = model(&settings);
    let dictionary = settings.dictionary();
    let entry = |kind, text: String, heard, languages| Entry {
        kind,
        words: count_words(&text),
        text,
        heard,
        languages,
        app: meta.app.clone(),
        ..Entry::default()
    };
    if let Some(target) = meta.target {
        let (title, body) = state
            .documents
            .lock()
            .unwrap()
            .get(target.id)
            .map(|d| (d.title.clone(), d.body.clone()))
            .ok_or_else(|| "This document was deleted.".to_string())?;
        let input = DocumentInput {
            audio: samples.to_vec(),
            heard,
            write_in: target.write_in,
            dictionary,
            snippets: settings.snippets,
            style: target.kind.style(),
            title,
            body,
        };
        let change = talkam_core::write_document(input, &plotweaver, &model).await?;
        put_in_document(app, target.id, &change)?;
        return Ok(entry(Kind::Dictation, change.insert, change.heard, change.languages));
    }
    if meta.mode == Mode::Command {
        let result = command(
            CommandInput { audio: samples.to_vec(), heard, selection: meta.selection.clone(), dictionary, saved: settings.commands },
            &plotweaver,
            &model,
        )
        .await?;
        return Ok(entry(Kind::Command, result.text, result.instruction, result.languages));
    }
    let style = if settings.styles_by_app { style_for_app(meta.app.as_deref(), &settings.app_styles) } else { Style::Plain };
    let input = DictationInput {
        audio: samples.to_vec(),
        heard,
        write_in: meta.write_in,
        dictionary,
        snippets: settings.snippets,
        style,
        cleanup: settings.cleanup,
    };
    let result = dictate(input, &plotweaver, &model).await?;
    let kind = if result.snippet.is_some() { Kind::Snippet } else { Kind::Dictation };
    Ok(Entry { html: result.html, ..entry(kind, result.text, result.heard, result.languages) })
}

#[derive(Clone, Serialize)]
struct WriteChange<'a> {
    id: u64,
    #[serde(flatten)]
    change: &'a DocumentChange,
}

/// The open document takes the change at the cursor. One that was closed meanwhile takes it at
/// the end.
fn put_in_document(app: &AppHandle, id: u64, change: &DocumentChange) -> Result<(), String> {
    let state = app.state::<AppState>();
    let open = state.write_target.lock().unwrap().is_some_and(|t| t.id == id);
    if open {
        return app.emit_to("main", "write-change", WriteChange { id, change }).map_err(|_| "Could not add it to the document.".into());
    }
    if !state.documents.lock().unwrap().apply(id, change) {
        return Err("This document was deleted.".into());
    }
    state.save_documents()
}

/// Puts a recording that has no text yet in the history, where it can be retried.
fn keep(app: &AppHandle, id: u64, seconds: f64, progress: Progress, problem: String) {
    let state = app.state::<AppState>();
    let meta = state.recordings.meta(id);
    let kind = if meta.as_ref().is_some_and(|m| m.mode == Mode::Command) { Kind::Command } else { Kind::Dictation };
    save(
        app,
        Entry {
            at: now_ms(),
            kind,
            app: meta.and_then(|m| m.app),
            seconds,
            progress,
            problem: Some(problem),
            recording: Some(id),
            ..Entry::default()
        },
    );
}

/// Saves a finished text, unless the person chose to keep no history. `must_keep` is for one
/// that could not be typed, which would be lost otherwise.
pub fn remember(app: &AppHandle, entry: Entry, must_keep: bool) -> Entry {
    let state = app.state::<AppState>();
    if entry.kind != Kind::VoiceNote && !entry.text.is_empty() {
        *state.last_text.lock().unwrap() = Some((entry.text.clone(), entry.html.clone()));
    }
    if must_keep || state.settings().keep_history != KeepHistory::Never {
        return save(app, entry);
    }
    if let Some(recording) = entry.recording {
        state.recordings.delete(recording);
    }
    state.history.lock().unwrap().tally(&entry);
    state.save_history();
    let _ = app.emit("history", ());
    entry
}

pub fn save(app: &AppHandle, entry: Entry) -> Entry {
    let state = app.state::<AppState>();
    let (saved, dropped) = state.history.lock().unwrap().add(entry);
    dropped.into_iter().for_each(|id| state.recordings.delete(id));
    state.save_history();
    let _ = app.emit("history", &saved);
    saved
}

/// Writes a saved recording again. The text goes in the history, or in the document it was
/// spoken into. It is never typed, because the person has moved on to something else.
pub async fn rewrite(app: &AppHandle, entry_id: u64) -> Result<Entry, String> {
    let state = app.state::<AppState>();
    let mut entry = state.history.lock().unwrap().get(entry_id).ok_or("This recording was deleted.")?;
    let id = entry.recording.ok_or("There is no recording to write.")?;
    let gone = || "The recording is no longer on this computer.".to_string();
    let mut meta = state.recordings.meta(id).ok_or_else(gone)?;
    let samples = state.recordings.samples(id).ok_or_else(gone)?;
    if !state.rewriting.lock().unwrap().insert(entry_id) {
        return Err("This one is being written already.".into());
    }
    let was_done = entry.progress == Progress::Done;
    if was_done {
        // Its words are in the document already. Writing it again only changes the history.
        meta.target = None;
    }
    let result = write(app, &meta, &samples, None).await;
    state.rewriting.lock().unwrap().remove(&entry_id);
    // Deleted while it was being written.
    if state.history.lock().unwrap().get(entry_id).is_none() {
        return Err("This recording was deleted.".into());
    }
    let outcome = match result {
        Ok(written) => {
            let kept = state.settings().keep_recordings;
            if !kept {
                state.recordings.delete(id);
            }
            entry = Entry { id: entry.id, at: entry.at, seconds: entry.seconds, recording: kept.then_some(id), written_at: now_ms(), ..written };
            Ok(entry.clone())
        }
        // A text that is already there is never replaced by an error.
        Err(problem) if was_done => return Err(problem.message),
        Err(problem) => {
            entry.progress = if problem.temporary { Progress::Waiting } else { Progress::Failed };
            entry.problem = Some(problem.message.clone());
            Err(problem.message)
        }
    };
    state.history.lock().unwrap().update(&entry);
    state.save_history();
    let _ = app.emit("history", &entry);
    outcome
}

/// Writes recordings that are waiting for the internet or a busy service, oldest first, for as
/// long as the app runs.
pub fn write_waiting(app: AppHandle) {
    const CHECK_EVERY: Duration = Duration::from_secs(15);
    const SLOWEST: Duration = Duration::from_secs(5 * 60);
    tauri::async_runtime::spawn(async move {
        let mut wait = CHECK_EVERY;
        loop {
            tokio::time::sleep(wait).await;
            let state = app.state::<AppState>();
            let waiting = state.history.lock().unwrap().waiting();
            if waiting.is_empty() {
                wait = CHECK_EVERY;
                continue;
            }
            let Ok(plotweaver) = plotweaver() else { continue };
            if !matches!(*state.session.lock().unwrap(), Session::Idle) || !plotweaver.reachable().await {
                continue;
            }
            let mut written = 0;
            for id in waiting {
                match rewrite(&app, id).await {
                    Ok(_) => written += 1,
                    // Still not working: leave the others for the next round.
                    Err(_) if state.history.lock().unwrap().waiting().contains(&id) => break,
                    Err(_) => {}
                }
            }
            // A busy service is asked less and less often.
            wait = if written > 0 { CHECK_EVERY } else { (wait * 2).min(SLOWEST) };
            if written > 0 && matches!(*state.session.lock().unwrap(), Session::Idle) {
                let message = match written {
                    1 => "Your saved recording is written. It's in History.".to_string(),
                    n => format!("{n} saved recordings are written. They're in History."),
                };
                say(&app, "notice", Mode::Dictate, message);
            }
        }
    });
}

/// Pastes the last text again where the cursor is.
pub fn paste_last(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !matches!(*state.session.lock().unwrap(), Session::Idle) {
        return;
    }
    let kept = || state.history.lock().unwrap().last_text().map(|text| (text, None));
    let last = state.last_text.lock().unwrap().clone().or_else(kept);
    let Some((text, html)) = last else {
        return fail(app, Mode::Dictate, "There is nothing to paste yet.".into());
    };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(message) = system::paste(&app, &text, html.as_deref()) {
            fail(&app, Mode::Dictate, message);
        }
    });
}

/// Swaps the last text for the exact words that were said, and back again.
pub fn swap_last(app: &AppHandle) {
    let state = app.state::<AppState>();
    if !matches!(*state.session.lock().unwrap(), Session::Idle) {
        return;
    }
    // Taken out while it is swapped, so pressing twice quickly does it once.
    let Some(typed) = state.typed.lock().unwrap().take() else {
        return say(app, "notice", Mode::Dictate, "Talk first. Then this swaps what I wrote for your exact words.".into());
    };
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let (now, other) = if typed.showing_exact { (&typed.exact, &typed.clean) } else { (&typed.clean, &typed.exact) };
        let problem = if now.trim() == other.trim() {
            Some("Those are your exact words already.".to_string())
        } else if !system::still_in_front(typed.window.as_ref()) {
            Some("Go back to where I typed it, then press the keys again.".to_string())
        } else {
            match system::replace_typed(&app, now, other) {
                Ok(true) => None,
                Ok(false) => {
                    let what = if typed.showing_exact { "the clean text" } else { "your exact words" };
                    let copied = system::copy(other).is_ok();
                    Some(if copied {
                        format!("I couldn't find what I typed, so I copied {what}. Paste it where you want it.")
                    } else {
                        "I couldn't find what I typed. Your exact words are in History.".to_string()
                    })
                }
                Err(message) => Some(message),
            }
        };
        let swapped = problem.is_none();
        let showing_exact = typed.showing_exact != swapped;
        state.typed.lock().unwrap().get_or_insert(Typed { showing_exact, ..typed });
        if let Some(message) = problem {
            say(&app, "notice", Mode::Dictate, message);
        }
    });
}

/// Runs a saved command on the selected text, from its shortcut.
pub fn run_saved(app: &AppHandle, name: &str) {
    let state = app.state::<AppState>();
    let settings = state.settings();
    let Some(saved) = settings.commands.iter().find(|c| c.name == name).cloned() else { return };
    if !matches!(*state.session.lock().unwrap(), Session::Idle) {
        return;
    }
    if !system::can_type() {
        system::ask_to_type();
        return fail(app, Mode::Command, "Allow Talk Am under Accessibility in System Settings, then try again.".into());
    }
    let Ok(window) = allowed_window(app, Mode::Command) else { return };
    let id = state.next_id();
    *state.session.lock().unwrap() = Session::Working { id, mode: Mode::Command, target: None, window: window.clone() };
    sync_escape(app);
    emit(app, "writing", Mode::Command, false, Some(saved.name.clone()));
    pill::show(app);

    let handle = app.clone();
    let worker = tauri::async_runtime::spawn(async move {
        let app = handle;
        let result = apply_saved(&app, saved.instruction, window.as_ref()).await;
        let state = app.state::<AppState>();
        let notice = match &result {
            // Checked again here because Esc may have been pressed at the last moment.
            Ok(entry) if matches!(*state.session.lock().unwrap(), Session::Working { id: active, .. } if active == id) => {
                put(&app, window, entry).await
            }
            _ => None,
        };
        {
            let mut session = state.session.lock().unwrap();
            if !matches!(*session, Session::Working { id: active, .. } if active == id) {
                return;
            }
            *session = Session::Idle;
        }
        state.worker.lock().unwrap().take();
        end(&app, Mode::Command, None);
        match result {
            Ok(entry) => {
                remember(&app, entry, notice.is_some());
                if let Some(message) = notice {
                    say(&app, "notice", Mode::Command, message);
                }
            }
            Err(message) => fail(&app, Mode::Command, message),
        }
    });
    *state.worker.lock().unwrap() = Some(worker);
}

async fn apply_saved(app: &AppHandle, instruction: String, window: Option<&FrontWindow>) -> Result<Entry, String> {
    let settings = app.state::<AppState>().settings();
    let handle = app.clone();
    let selection = tauri::async_runtime::spawn_blocking(move || system::selected_text(&handle))
        .await
        .map_err(|_| "Could not read the selected text.".to_string())??;
    if selection.is_none() {
        return Err("Select some text first, then press the keys.".into());
    }
    let heard = Transcript { text: instruction, ..Transcript::default() };
    let input = CommandInput { heard: Some(heard), selection, dictionary: settings.dictionary(), ..CommandInput::default() };
    let plotweaver = plotweaver().map_err(|e| e.to_string())?;
    let result = command(input, &plotweaver, &model(&settings)).await.map_err(|e| e.to_string())?;
    Ok(Entry {
        at: now_ms(),
        kind: Kind::Command,
        words: count_words(&result.text),
        text: result.text,
        heard: result.instruction,
        app: window.and_then(FrontWindow::app),
        ..Entry::default()
    })
}

/// Work that comes round while the app runs: forgetting old texts, and watching the cost.
pub fn housekeeping(app: AppHandle) {
    const EVERY: Duration = Duration::from_secs(10 * 60);
    /// Every sixth time, so once an hour.
    const COST_EVERY: u32 = 6;
    tauri::async_runtime::spawn(async move {
        let mut round = 0u32;
        loop {
            let state = app.state::<AppState>();
            if state.tidy_history() {
                let _ = app.emit("history", ());
            }
            if round % COST_EVERY == 1 {
                check_cost(&app).await;
            }
            round = round.wrapping_add(1);
            tokio::time::sleep(EVERY).await;
        }
    });
}

/// What PlotWeaver says this account has used since the first of the month.
pub async fn usage_this_month() -> Result<talkam_core::Usage, String> {
    let today = day(now_ms());
    plotweaver().map_err(|e| e.to_string())?.usage(&format!("{}-01", &today[..7]), &today).await.map_err(|e| e.to_string())
}

/// Warns once when the month's cost gets near the amount the person set, and once when it
/// gets there.
async fn check_cost(app: &AppHandle) {
    let state = app.state::<AppState>();
    let limit = state.settings().monthly_alert;
    if limit <= 0.0 {
        return;
    }
    let Ok(usage) = usage_this_month().await else { return };
    let Some(level) = cost_level(usage.cost, limit) else { return };
    let mark = format!("{} {limit} {level}", &day(now_ms())[..7]);
    let reached = format!("{} {limit} 100", &day(now_ms())[..7]);
    {
        let mut history = state.history.lock().unwrap();
        if history.alerted == mark || history.alerted == reached {
            return;
        }
        history.alerted = mark;
    }
    state.save_history();
    if matches!(*state.session.lock().unwrap(), Session::Idle) {
        let spent = format!("{:.2} {}", usage.cost, usage.currency);
        say(app, "notice", Mode::Dictate, if level == 100 {
            format!("PlotWeaver has cost {spent} this month. That is the amount you set.")
        } else {
            format!("PlotWeaver has cost {spent} this month, close to the amount you set.")
        });
    }
}

fn cost_level(cost: f64, limit: f64) -> Option<u8> {
    if cost >= limit {
        Some(100)
    } else {
        (cost >= limit * 0.8).then_some(80)
    }
}

/// A moment as a date in UTC, like 2026-12-27.
fn day(ms: u64) -> String {
    // Howard Hinnant's days-to-date arithmetic, which counts years from 1 March.
    let days = (ms / 86_400_000) as i64 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Plays a recording from the history.
pub fn play_recording(app: &AppHandle, recording: u64) -> Result<(), String> {
    let state = app.state::<AppState>();
    let samples = state.recordings.samples(recording).ok_or("The recording is no longer on this computer.")?;
    play(app, move |app, id| async move {
        let state = app.state::<AppState>();
        state.player.play(encode_wav(&samples));
        wait_for_player(&app, id).await;
        Ok(())
    })
}

/// Reads the selected text aloud in the chosen language. Pressing again stops it.
fn read_pressed(app: &AppHandle) {
    let state = app.state::<AppState>();
    let id = {
        let mut session = state.session.lock().unwrap();
        match &*session {
            Session::Reading { .. } => {
                *session = Session::Idle;
                drop(session);
                state.player.stop();
                end(app, Mode::Read, None);
                return;
            }
            Session::Idle => {
                drop(session);
                if allowed_window(app, Mode::Read).is_err() {
                    return;
                }
                let id = state.next_id();
                *state.session.lock().unwrap() = Session::Reading { id };
                id
            }
            _ => return,
        }
    };
    sync_escape(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let handle = app.clone();
        let selection = tauri::async_runtime::spawn_blocking(move || system::selected_text(&handle)).await;
        let text = match selection {
            Ok(Ok(Some(text))) => text,
            Ok(Err(message)) => return end_reading(&app, id, Some(message)),
            _ => return end_reading(&app, id, Some("Select some text first, then press the shortcut.".into())),
        };
        let language = app.state::<AppState>().settings().read_in;
        emit(&app, "reading", Mode::Read, false, Some(language.label().into()));
        pill::show(&app);
        if let Err(message) = speak(&app, id, &text, language).await {
            return end_reading(&app, id, Some(message));
        }
        end_reading(&app, id, None);
    });
}

/// Voices text clip by clip, starting playback on the first, then waits for it to finish.
/// Stops early when the reading `id` is no longer the current session.
pub async fn speak(app: &AppHandle, id: u64, text: &str, language: talkam_core::Language) -> Result<(), String> {
    let state = app.state::<AppState>();
    let still_reading = || matches!(*state.session.lock().unwrap(), Session::Reading { id: active } if active == id);
    let plotweaver = plotweaver().map_err(|e| e.to_string())?;
    read_aloud(text, language, &plotweaver, |clip| {
        if still_reading() {
            state.player.play(clip);
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    wait_for_player(app, id).await;
    Ok(())
}

async fn wait_for_player(app: &AppHandle, id: u64) {
    let state = app.state::<AppState>();
    let playing = || matches!(*state.session.lock().unwrap(), Session::Reading { id: active } if active == id);
    tokio::time::sleep(Duration::from_millis(250)).await;
    while playing() && state.player.busy() {
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

fn end_reading(app: &AppHandle, id: u64, error: Option<String>) {
    let state = app.state::<AppState>();
    {
        let mut session = state.session.lock().unwrap();
        if !matches!(*session, Session::Reading { id: active } if active == id) {
            return;
        }
        *session = Session::Idle;
    }
    sync_escape(app);
    match error {
        Some(message) => fail(app, Mode::Read, message),
        None => end(app, Mode::Read, None),
    }
}

/// Starts reading text from the app's own window, such as a voice note's transcript.
pub fn read_text(app: &AppHandle, text: String) -> Result<(), String> {
    let language = app.state::<AppState>().settings().read_in;
    play(app, move |app, id| async move { speak(&app, id, &text, language).await })
}

/// Runs something that makes sound for the app's own window, one at a time, and tells the
/// window when it starts, ends or goes wrong.
fn play<F, Sound>(app: &AppHandle, sound: F) -> Result<(), String>
where
    F: FnOnce(AppHandle, u64) -> Sound + Send + 'static,
    Sound: std::future::Future<Output = Result<(), String>> + Send,
{
    let state = app.state::<AppState>();
    let id = {
        let mut session = state.session.lock().unwrap();
        if let Session::Reading { .. } = *session {
            state.player.stop();
        } else if !matches!(*session, Session::Idle) {
            return Err("Talk Am is busy. Try again in a moment.".into());
        }
        let id = state.next_id();
        *session = Session::Reading { id };
        id
    };
    sync_escape(app);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = app.emit("reading", true);
        let result = sound(app.clone(), id).await;
        let current = {
            let state = app.state::<AppState>();
            let mut session = state.session.lock().unwrap();
            let current = matches!(*session, Session::Reading { id: active } if active == id);
            if current {
                *session = Session::Idle;
            }
            current
        };
        sync_escape(&app);
        // Another sound may have taken over. Then the window is showing that one.
        if current || matches!(*app.state::<AppState>().session.lock().unwrap(), Session::Idle) {
            let _ = app.emit("reading", false);
        }
        if let Err(message) = result {
            let _ = app.emit("read-error", message);
        }
    });
    Ok(())
}

pub fn stop_reading(app: &AppHandle) {
    let state = app.state::<AppState>();
    let mut session = state.session.lock().unwrap();
    if let Session::Reading { .. } = *session {
        *session = Session::Idle;
        state.player.stop();
        drop(session);
        sync_escape(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LATER: Duration = Duration::from_secs(3);

    #[test]
    fn writes_dates() {
        assert_eq!(day(0), "1970-01-01");
        assert_eq!(day(1_798_412_400_000), "2026-12-27");
        assert_eq!(day(1_709_164_800_000), "2024-02-29");
        assert_eq!(day(1_798_761_600_000), "2027-01-01");
    }

    #[test]
    fn warns_near_the_amount_and_at_it() {
        assert_eq!(cost_level(7.9, 10.0), None);
        assert_eq!(cost_level(8.0, 10.0), Some(80));
        assert_eq!(cost_level(10.0, 10.0), Some(100));
    }

    #[test]
    fn warns_when_the_microphone_is_muted_and_stops_when_it_is_not() {
        let mut watch = Watch::new();
        assert_eq!(watch.hear(0.0, Duration::from_millis(500)), None, "not before two seconds");
        assert_eq!(watch.hear(0.0, LATER), Some(true));
        assert_eq!(watch.hear(0.0, LATER), None, "only once");
        assert_eq!(watch.hear(0.2, LATER), Some(false));
    }

    #[test]
    fn a_pause_in_a_quiet_room_is_not_a_problem() {
        let mut watch = Watch::new();
        watch.hear(0.2, Duration::from_secs(1));
        assert_eq!(watch.hear(0.002, LATER), None);
    }

    #[test]
    fn warns_when_the_microphone_goes_dead_halfway() {
        let mut watch = Watch::new();
        watch.hear(0.2, LATER);
        watch.sound_at = Instant::now().checked_sub(LATER).unwrap();
        assert_eq!(watch.hear(0.0, LATER * 3), Some(true));
    }
}
