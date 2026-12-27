use crate::audio::Recorder;
use crate::documents::{Documents, WriteTarget};
use crate::history::{now_ms, Entry, History, Kind, Progress};
use crate::player::Player;
use crate::recordings::{loudest, Meta, Recordings, KEEP_FOR_MS};
use crate::settings::{self, Settings};
use crate::system::FrontWindow;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;
use talkam_core::Transcript;
use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Dictate,
    Command,
    Read,
}

pub enum Session {
    Idle,
    Recording {
        mode: Mode,
        started: Instant,
        hands_free: bool,
        /// Where the person is talking, and where the text goes.
        window: Option<FrontWindow>,
        /// Also names the recording on disk.
        id: u64,
        /// What the recording is for, also saved beside it on disk.
        meta: Meta,
        /// Set when the words go into a document in the Write space instead of the app in front.
        target: Option<WriteTarget>,
    },
    Working { id: u64, mode: Mode, target: Option<WriteTarget> },
    Reading { id: u64 },
}

/// A live transcription running while the person talks. Dropping `audio` ends it.
pub struct Live {
    pub audio: mpsc::Sender<Vec<u8>>,
    pub task: tauri::async_runtime::JoinHandle<talkam_core::Result<Transcript>>,
}

pub struct AppState {
    pub settings: Mutex<Settings>,
    pub history: Mutex<History>,
    pub documents: Mutex<Documents>,
    /// The kind and language of the document open in the Write space, if any.
    pub write_target: Mutex<Option<WriteTarget>>,
    pub session: Mutex<Session>,
    pub recorder: Recorder,
    pub player: Player,
    pub live: Mutex<Option<Live>>,
    pub recordings: Recordings,
    /// The task writing the current dictation, to stop when the person presses Esc.
    pub worker: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    /// History entries being written again right now, so none is written twice at once.
    pub rewriting: Mutex<HashSet<u64>>,
    /// Whether Esc belongs to Talk Am at the moment.
    pub escape_taken: Mutex<bool>,
    /// The shortcuts that are registered now.
    pub shortcuts: Mutex<Vec<String>>,
    last_id: Mutex<u64>,
    /// Set when the shortcut could not be registered, usually because another app owns it.
    pub shortcut_error: Mutex<Option<String>>,
    settings_path: PathBuf,
    history_path: PathBuf,
    documents_path: PathBuf,
}

impl AppState {
    pub fn load(dir: PathBuf) -> Self {
        let settings_path = dir.join("settings.json");
        let history_path = dir.join("history.json");
        let documents_path = dir.join("documents.json");
        let recordings = Recordings::new(dir.join("recordings"));
        let mut history: History = settings::load(&history_path);
        if recover(&mut history, &recordings, now_ms()) {
            let _ = settings::save(&history_path, &history);
        }
        Self {
            settings: Mutex::new(settings::load(&settings_path)),
            history: Mutex::new(history),
            documents: Mutex::new(settings::load(&documents_path)),
            write_target: Mutex::new(None),
            session: Mutex::new(Session::Idle),
            recorder: Recorder::new(),
            player: Player::new(),
            live: Mutex::new(None),
            recordings,
            worker: Mutex::new(None),
            rewriting: Mutex::new(HashSet::new()),
            escape_taken: Mutex::new(false),
            shortcuts: Mutex::new(Vec::new()),
            last_id: Mutex::new(0),
            shortcut_error: Mutex::new(None),
            settings_path,
            history_path,
            documents_path,
        }
    }

    /// A new id that no earlier session or recording has, even from another day.
    pub fn next_id(&self) -> u64 {
        let mut last = self.last_id.lock().unwrap();
        *last = now_ms().max(*last + 1);
        *last
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    pub fn save_settings(&self, value: Settings) -> Result<(), String> {
        settings::save(&self.settings_path, &value).map_err(|e| format!("Could not save settings: {e}"))?;
        *self.settings.lock().unwrap() = value;
        Ok(())
    }

    pub fn save_documents(&self) -> Result<(), String> {
        let documents = self.documents.lock().unwrap();
        settings::save(&self.documents_path, &*documents).map_err(|e| format!("Could not save your writing: {e}"))
    }

    pub fn save_history(&self) {
        let history = self.history.lock().unwrap();
        if let Err(error) = settings::save(&self.history_path, &*history) {
            eprintln!("could not save history: {error}");
        }
    }
}

/// Shorter recordings than this hold no words.
pub const MIN_SECONDS: f64 = 0.4;
/// Recordings where nothing was ever louder than this hold no words either.
pub const SILENT: f32 = 0.01;

/// Finds recordings that never became text, because the app closed or the power went, and puts
/// them in the history to be finished. Clears out recordings nobody needs any more. Returns
/// whether the history changed.
fn recover(history: &mut History, recordings: &Recordings, now: u64) -> bool {
    let mut changed = false;
    for entry in &mut history.entries {
        let Some(id) = entry.recording else { continue };
        let old = entry.progress == Progress::Done && now.saturating_sub(id) > KEEP_FOR_MS;
        if old || !recordings.exists(id) {
            recordings.delete(id);
            entry.recording = None;
            changed = true;
        }
    }
    recordings.sweep();
    let known: HashSet<u64> = history.entries.iter().filter_map(|e| e.recording).collect();
    for meta in recordings.all().into_iter().filter(|m| !known.contains(&m.id)) {
        let seconds = recordings.seconds(meta.id);
        if seconds < MIN_SECONDS || recordings.samples(meta.id).is_none_or(|s| loudest(&s) < SILENT) {
            recordings.delete(meta.id);
            continue;
        }
        history.add(Entry {
            at: meta.id,
            kind: if meta.mode == Mode::Command { Kind::Command } else { Kind::Dictation },
            app: meta.app,
            seconds,
            progress: Progress::Unfinished,
            problem: Some("Talk Am closed before this was written.".into()),
            recording: Some(meta.id),
            ..Entry::default()
        });
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recordings::tests::{meta, temporary};

    #[test]
    fn a_recording_cut_off_by_a_crash_comes_back() {
        let recordings = Recordings::new(temporary("recover"));
        recordings.start(&meta(1_000)).unwrap().add(&vec![5_000; 16_000]).unwrap();
        recordings.start(&meta(2_000)).unwrap().add(&vec![0; 16_000]).unwrap();
        recordings.start(&meta(3_000)).unwrap().add(&[5_000; 10]).unwrap();

        let mut history = History::default();
        assert!(recover(&mut history, &recordings, 4_000));
        assert_eq!(history.entries.len(), 1, "silence and taps are not worth finishing");
        assert_eq!(history.entries[0].recording, Some(1_000));
        assert_eq!(history.entries[0].progress, Progress::Unfinished);
        assert_eq!(history.entries[0].seconds, 1.0);
        assert!(!recordings.exists(2_000) && !recordings.exists(3_000));
        assert!(!recover(&mut history, &recordings, 4_000), "only found once");
    }

    #[test]
    fn kept_recordings_go_after_two_weeks_but_unwritten_ones_stay() {
        let recordings = Recordings::new(temporary("keep"));
        let mut history = History::default();
        for (id, progress) in [(1, Progress::Done), (2, Progress::Failed)] {
            recordings.start(&meta(id)).unwrap().add(&[1; 10]).unwrap();
            history.add(Entry { recording: Some(id), progress, ..Entry::default() });
        }
        assert!(recover(&mut history, &recordings, KEEP_FOR_MS + 10));
        assert!(!recordings.exists(1));
        assert!(recordings.exists(2));
        assert_eq!(history.entries.iter().filter_map(|e| e.recording).collect::<Vec<_>>(), vec![2]);
    }
}
