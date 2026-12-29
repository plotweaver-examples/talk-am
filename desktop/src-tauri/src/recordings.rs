//! Every recording is written to disk while the person talks, and deleted once its text is
//! safe. If the internet drops, the app closes or the power goes, the sound is still here.

use crate::documents::WriteTarget;
use crate::state::Mode;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use talkam_core::{pcm_bytes, pcm_samples, WriteIn, SAMPLE_RATE};

/// How often the sound is pushed all the way to the disk, so a power cut loses at most this much.
const SYNC_EVERY: Duration = Duration::from_secs(2);
/// Kept recordings are deleted after this long.
pub const KEEP_FOR_MS: u64 = 14 * 86_400_000;

/// What is needed to write a recording later, on its own.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    /// When it was made, in milliseconds. Also its name on disk.
    pub id: u64,
    pub mode: Mode,
    pub app: Option<String>,
    pub write_in: WriteIn,
    /// The document it was spoken into, when it was made in the Write space.
    pub target: Option<WriteTarget>,
    /// For command mode, the text that was selected.
    pub selection: Option<String>,
}

pub struct Recordings {
    dir: PathBuf,
}

/// Adds sound to a recording as it is made.
pub struct Writer {
    file: File,
    synced: Instant,
}

impl Writer {
    pub fn add(&mut self, samples: &[i16]) -> std::io::Result<()> {
        self.file.write_all(&pcm_bytes(samples))?;
        if self.synced.elapsed() >= SYNC_EVERY {
            self.file.sync_data()?;
            self.synced = Instant::now();
        }
        Ok(())
    }
}

impl Recordings {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn sound(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.pcm"))
    }

    fn details(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    pub fn start(&self, meta: &Meta) -> std::io::Result<Writer> {
        self.save_meta(meta)?;
        let file = File::create(self.sound(meta.id))?;
        Ok(Writer { file, synced: Instant::now() })
    }

    pub fn save_meta(&self, meta: &Meta) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let mut file = File::create(self.details(meta.id))?;
        file.write_all(&serde_json::to_vec(meta)?)?;
        file.sync_data()
    }

    /// Replaces the sound with the complete recording, through a temporary file so a crash
    /// halfway keeps the old one.
    pub fn complete(&self, id: u64, samples: &[i16]) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let temporary = self.dir.join(format!("{id}.tmp"));
        let mut file = File::create(&temporary)?;
        file.write_all(&pcm_bytes(samples))?;
        file.sync_data()?;
        drop(file);
        fs::rename(temporary, self.sound(id))
    }

    pub fn meta(&self, id: u64) -> Option<Meta> {
        serde_json::from_slice(&fs::read(self.details(id)).ok()?).ok()
    }

    pub fn samples(&self, id: u64) -> Option<Vec<i16>> {
        Some(pcm_samples(&fs::read(self.sound(id)).ok()?))
    }

    pub fn exists(&self, id: u64) -> bool {
        self.sound(id).exists()
    }

    pub fn seconds(&self, id: u64) -> f64 {
        fs::metadata(self.sound(id)).map_or(0.0, |m| m.len() as f64 / 2.0 / SAMPLE_RATE as f64)
    }

    pub fn delete(&self, id: u64) {
        let _ = fs::remove_file(self.sound(id));
        let _ = fs::remove_file(self.details(id));
    }

    /// Removes files that belong to no recording, such as one deleted while it was being saved.
    pub fn sweep(&self) {
        for entry in fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let id = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<u64>().ok());
            if path.extension().is_some_and(|e| e != "json") && id.is_none_or(|id| !self.details(id).exists()) {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// The recordings on disk, oldest first.
    pub fn all(&self) -> Vec<Meta> {
        let mut found: Vec<Meta> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.path().file_name()?.to_str()?.strip_suffix(".json")?.parse::<u64>().ok())
            .filter_map(|id| self.meta(id))
            .collect();
        found.sort_by_key(|meta| meta.id);
        found
    }
}

/// How loud the loudest moment was, from 0 to 1.
pub fn loudest(samples: &[i16]) -> f32 {
    samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0) as f32 / i16::MAX as f32
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn temporary(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("talk-am-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    pub fn meta(id: u64) -> Meta {
        Meta { id, mode: Mode::Dictate, app: Some("Slack".into()), write_in: WriteIn::En, target: None, selection: None }
    }

    #[test]
    fn sound_is_readable_before_the_recording_ends() {
        let recordings = Recordings::new(temporary("unfinished"));
        let mut writer = recordings.start(&meta(7)).unwrap();
        writer.add(&[1, 2, 3]).unwrap();
        writer.add(&[4]).unwrap();
        // The app dies here: nothing is closed or completed.
        std::mem::forget(writer);

        let found = recordings.all();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].app.as_deref(), Some("Slack"));
        assert_eq!(recordings.samples(7).unwrap(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn completing_and_deleting() {
        let recordings = Recordings::new(temporary("complete"));
        recordings.start(&meta(8)).unwrap().add(&[1]).unwrap();
        recordings.complete(8, &vec![0; 32_000]).unwrap();
        assert_eq!(recordings.seconds(8), 2.0);
        recordings.sweep();
        assert!(recordings.exists(8));
        recordings.delete(8);
        assert!(!recordings.exists(8));
        recordings.complete(9, &[1]).unwrap();
        recordings.sweep();
        assert!(!recordings.exists(9), "sound with nothing to say what it is");
        assert!(recordings.all().is_empty());
    }
}
