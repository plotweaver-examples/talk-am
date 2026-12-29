use serde::{Deserialize, Serialize};
use crate::holdkey::HoldKey;
use crate::pill::Place;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use talkam_core::{AppStyle, Cleanup, Dictionary, Language, SavedCommand, Snippet, WriteIn};

/// How long finished dictations stay in the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KeepHistory {
    #[default]
    Always,
    /// For 24 hours.
    Day,
    /// Not at all. A recording that could not be written yet is still kept until it is.
    Never,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub onboarded: bool,
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub write_in: WriteIn,
    pub words: Vec<String>,
    /// How some of those words sound, for when they are heard wrongly.
    pub sounds_like: BTreeMap<String, Vec<String>>,
    pub cleanup: Cleanup,
    pub commands: Vec<SavedCommand>,
    pub snippets: Vec<Snippet>,
    pub app_styles: Vec<AppStyle>,
    pub styles_by_app: bool,
    /// One key held on its own to talk. The dictate shortcut works as well.
    pub hold_key: HoldKey,
    pub dictate_shortcut: String,
    pub command_shortcut: String,
    pub read_shortcut: String,
    /// Pastes the last text again.
    pub paste_shortcut: String,
    /// Swaps the last text for the exact words, and back.
    pub swap_shortcut: String,
    /// The language selected text is read aloud in.
    pub read_in: Language,
    /// Shows words in the overlay while you talk.
    pub live_words: bool,
    pub sounds: bool,
    /// Microphones in the order to use them. Empty means the computer's default.
    pub microphones: Vec<String>,
    /// Keeps each recording for 14 days instead of deleting it once its text is written.
    pub keep_recordings: bool,
    /// Sends sound compressed and turns live words off.
    pub data_saver: bool,
    pub keep_history: KeepHistory,
    /// Apps and sites where Talk Am does nothing.
    pub blocked_apps: Vec<String>,
    pub pill: Place,
    /// Installs new versions by itself when nobody is talking.
    pub auto_update: bool,
    /// Says so when this month's PlotWeaver cost gets near this amount. 0 is off.
    pub monthly_alert: f64,
}

impl Settings {
    pub fn dictionary(&self) -> Dictionary {
        Dictionary { words: self.words.clone(), sounds: self.sounds_like.clone() }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let (dictate, command, read, paste, swap) = if cfg!(target_os = "macos") {
            ("Alt+Space", "Alt+Shift+Space", "Alt+Shift+R", "Alt+Shift+V", "Alt+Shift+X")
        } else {
            ("Ctrl+Shift+Space", "Ctrl+Alt+Space", "Ctrl+Alt+R", "Ctrl+Alt+V", "Ctrl+Alt+X")
        };
        Self {
            onboarded: false,
            provider: "anthropic".into(),
            model: String::new(),
            base_url: String::new(),
            write_in: WriteIn::Spoken,
            words: Vec::new(),
            sounds_like: BTreeMap::new(),
            cleanup: Cleanup::Clean,
            commands: Vec::new(),
            snippets: Vec::new(),
            app_styles: Vec::new(),
            styles_by_app: true,
            hold_key: HoldKey::default_for_platform(),
            dictate_shortcut: dictate.into(),
            command_shortcut: command.into(),
            read_shortcut: read.into(),
            paste_shortcut: paste.into(),
            swap_shortcut: swap.into(),
            read_in: Language::Yo,
            live_words: true,
            sounds: true,
            microphones: Vec::new(),
            keep_recordings: false,
            data_saver: false,
            keep_history: KeepHistory::Always,
            blocked_apps: Vec::new(),
            pill: Place::Bottom,
            // A new version of an unsigned Mac app has to be allowed to type all over again, so
            // there the person picks the moment.
            auto_update: !cfg!(target_os = "macos"),
            monthly_alert: 0.0,
        }
    }
}

/// The version before this one, for when a power cut spoils the file.
fn backup(path: &Path) -> PathBuf {
    path.with_extension("bak")
}

pub fn load<T: Default + for<'de> Deserialize<'de>>(path: &Path) -> T {
    let read = |path: &Path| std::fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
    read(path).or_else(|| read(&backup(path))).unwrap_or_default()
}

/// Writes to a temporary file first and pushes it all the way to the disk, so neither a crash
/// nor a power cut leaves half a file behind. The version before stays beside it.
pub fn save<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temporary = path.with_extension("tmp");
    let mut file = std::fs::File::create(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.sync_all()?;
    drop(file);
    if path.exists() {
        let _ = std::fs::rename(path, backup(path));
    }
    std::fs::rename(temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recordings::tests::temporary;

    #[test]
    fn a_spoiled_file_comes_back_from_the_version_before() {
        let path = temporary("backup").join("documents.json");
        save(&path, &vec!["one"]).unwrap();
        save(&path, &vec!["one", "two"]).unwrap();
        assert_eq!(load::<Vec<String>>(&path), vec!["one", "two"]);
        std::fs::write(&path, b"\0\0\0").unwrap();
        assert_eq!(load::<Vec<String>>(&path), vec!["one"]);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(load::<Vec<String>>(&path), vec!["one"]);
    }

    #[test]
    fn settings_from_older_versions_keep_everything() {
        let old = r#"{"onboarded":true,"words":["Adaeze"],"snippets":[{"trigger":"a","text":"b"}],"liveWords":false}"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert!(settings.onboarded && !settings.live_words);
        assert_eq!(settings.words, vec!["Adaeze"]);
        assert_eq!(settings.cleanup, Cleanup::Clean);
        assert_eq!(settings.keep_history, KeepHistory::Always);
    }
}
