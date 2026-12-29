use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_ENTRIES: usize = 2000;
/// An average typing speed, used to estimate the time Talk Am saved.
const TYPING_WPM: f64 = 40.0;
const DAY_MS: u64 = 86_400_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Dictation,
    Command,
    Snippet,
    #[serde(rename = "voicenote")]
    VoiceNote,
}

/// How far a dictation got. Anything but `Done` still has its recording, and no text yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Progress {
    #[default]
    Done,
    /// Will be written by itself, once the internet or the service is back.
    Waiting,
    /// Needs the person to fix something, then retry.
    Failed,
    /// Talk Am closed, or the power went, before it was written.
    Unfinished,
    /// The person pressed Esc.
    Cancelled,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: u64,
    pub at: u64,
    pub kind: Kind,
    pub text: String,
    pub heard: String,
    pub languages: Vec<String>,
    pub app: Option<String>,
    pub words: usize,
    pub seconds: f64,
    #[serde(default)]
    pub progress: Progress,
    /// Why it was not written.
    #[serde(default)]
    pub problem: Option<String>,
    /// The recording on disk, while there is one.
    #[serde(default)]
    pub recording: Option<u64>,
    /// The text with its formatting, when it was a snippet that has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    /// When it was written, if that was later than when it was said.
    #[serde(default)]
    pub written_at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Totals {
    pub words: u64,
    pub dictations: u64,
    pub seconds: f64,
    /// Words on each recent day, and how often each language was heard. Only counts, so they
    /// can stay when the texts are not kept.
    pub days: BTreeMap<u64, u64>,
    pub languages: BTreeMap<String, u64>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub entries: Vec<Entry>,
    pub totals: Totals,
    /// The month and level of the last cost warning, so each is given once.
    pub alerted: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub words: u64,
    pub dictations: u64,
    pub minutes_saved: f64,
    pub words_per_minute: f64,
    /// Words dictated on each of the last 14 days, oldest first.
    pub last_14_days: Vec<u64>,
    pub languages: Vec<(String, u64)>,
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn count_words(text: &str) -> usize {
    text.split_whitespace().count()
}

fn spoken(entry: &Entry) -> bool {
    entry.kind != Kind::VoiceNote && entry.progress == Progress::Done && entry.seconds > 0.0
}

impl History {
    /// Adds an entry at the top. Also returns the recordings of entries that fell off the end.
    pub fn add(&mut self, mut entry: Entry) -> (Entry, Vec<u64>) {
        entry.id = self.entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        self.tally(&entry);
        self.entries.insert(0, entry.clone());
        let dropped = self.entries.split_off(self.entries.len().min(MAX_ENTRIES));
        (entry, dropped.into_iter().filter_map(|e| e.recording).collect())
    }

    /// Voice notes are other people's words, and a saved command is not speech, so neither
    /// counts as words you dictated.
    pub fn tally(&mut self, entry: &Entry) {
        if !spoken(entry) {
            return;
        }
        self.fill_in();
        self.totals.words += entry.words as u64;
        self.totals.dictations += 1;
        self.totals.seconds += entry.seconds;
        self.count(entry);
    }

    fn count(&mut self, entry: &Entry) {
        let day = entry.at / DAY_MS;
        *self.totals.days.entry(day).or_default() += entry.words as u64;
        while self.totals.days.len() > 31 {
            self.totals.days.pop_first();
        }
        for code in &entry.languages {
            *self.totals.languages.entry(code.clone()).or_default() += 1;
        }
    }

    /// Older versions counted days and languages from the entries each time.
    pub fn fill_in(&mut self) {
        if !self.totals.days.is_empty() {
            return;
        }
        let entries: Vec<Entry> = self.entries.iter().rev().filter(|e| spoken(e)).cloned().collect();
        entries.iter().for_each(|e| self.count(e));
    }

    /// Removes texts older than a day, and returns their recordings to delete too. One that is
    /// still waiting to be written stays.
    pub fn forget_old(&mut self, now: u64) -> Vec<u64> {
        let old = |e: &Entry| {
            matches!(e.progress, Progress::Done | Progress::Cancelled) && now.saturating_sub(e.at.max(e.written_at)) > DAY_MS
        };
        let (gone, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries).into_iter().partition(old);
        self.entries = kept;
        gone.into_iter().filter_map(|e| e.recording).collect()
    }

    /// Replaces an entry, as when a recording is written after all. It counts from then on.
    pub fn update(&mut self, entry: &Entry) {
        let Some(index) = self.entries.iter().position(|e| e.id == entry.id) else { return };
        if self.entries[index].progress != Progress::Done {
            self.tally(entry);
        }
        self.entries[index] = entry.clone();
    }

    pub fn get(&self, id: u64) -> Option<Entry> {
        self.entries.iter().find(|e| e.id == id).cloned()
    }

    pub fn waiting(&self) -> Vec<u64> {
        self.entries.iter().rev().filter(|e| e.progress == Progress::Waiting).map(|e| e.id).collect()
    }

    /// The newest text there is, for pasting it again.
    pub fn last_text(&self) -> Option<String> {
        self.entries
            .iter()
            .find(|e| e.progress == Progress::Done && e.kind != Kind::VoiceNote && !e.text.is_empty())
            .map(|e| e.text.clone())
    }

    pub fn search(&self, query: &str) -> Vec<Entry> {
        let query = query.trim().to_lowercase();
        self.entries
            .iter()
            .filter(|e| {
                query.is_empty()
                    || e.text.to_lowercase().contains(&query)
                    || e.heard.to_lowercase().contains(&query)
                    || e.app.as_deref().is_some_and(|a| a.to_lowercase().contains(&query))
            })
            .take(300)
            .cloned()
            .collect()
    }

    /// Removes an entry and returns its recording, to delete too.
    pub fn delete(&mut self, id: u64) -> Option<u64> {
        let index = self.entries.iter().position(|e| e.id == id)?;
        self.entries.remove(index).recording
    }

    /// Clears the list and returns its recordings, to delete too. The lifetime totals stay, so
    /// the stats keep counting.
    pub fn clear(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.entries).into_iter().filter_map(|e| e.recording).collect()
    }

    pub fn stats(&self, now: u64) -> Stats {
        let today = now / DAY_MS;
        let mut days = vec![0u64; 14];
        for (day, words) in &self.totals.days {
            let age = today.saturating_sub(*day);
            if age < 14 {
                days[13 - age as usize] += words;
            }
        }
        let mut languages: Vec<(String, u64)> = self.totals.languages.clone().into_iter().collect();
        languages.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let minutes_spoken = self.totals.seconds / 60.0;
        let typing_minutes = self.totals.words as f64 / TYPING_WPM;
        Stats {
            words: self.totals.words,
            dictations: self.totals.dictations,
            minutes_saved: (typing_minutes - minutes_spoken).max(0.0),
            words_per_minute: if minutes_spoken > 0.05 { self.totals.words as f64 / minutes_spoken } else { 0.0 },
            last_14_days: days,
            languages,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(at: u64, text: &str, seconds: f64) -> Entry {
        Entry {
            id: 0,
            at,
            kind: Kind::Dictation,
            text: text.into(),
            heard: text.into(),
            languages: vec!["pcm".into(), "en".into()],
            app: Some("Slack".into()),
            words: count_words(text),
            seconds,
            ..Entry::default()
        }
    }

    #[test]
    fn counts_and_estimates_time_saved() {
        let mut history = History::default();
        let now = 30 * DAY_MS;
        history.add(entry(now, &"word ".repeat(80), 30.0));
        history.add(entry(now - DAY_MS, &"word ".repeat(40), 15.0));
        let stats = history.stats(now);
        assert_eq!(stats.words, 120);
        assert_eq!(stats.dictations, 2);
        assert!((stats.minutes_saved - 2.25).abs() < 1e-9);
        assert!((stats.words_per_minute - 160.0).abs() < 1e-9);
        assert_eq!(stats.last_14_days[13], 80);
        assert_eq!(stats.last_14_days[12], 40);
        assert!(stats.languages.contains(&("pcm".into(), 2)));
    }

    #[test]
    fn keeps_totals_after_clearing() {
        let mut history = History::default();
        history.add(entry(0, "abeg come", 2.0));
        history.clear();
        assert!(history.search("").is_empty());
        assert_eq!(history.stats(0).words, 2);
    }

    #[test]
    fn forgets_old_texts_but_not_counts_or_unwritten_words() {
        let mut history = History::default();
        let now = 30 * DAY_MS;
        history.add(entry(now - 2 * DAY_MS, "old words here", 3.0));
        history.add(Entry { recording: Some(7), progress: Progress::Waiting, ..entry(now - 3 * DAY_MS, "", 3.0) });
        history.add(Entry { recording: Some(8), progress: Progress::Cancelled, ..entry(now - 3 * DAY_MS, "", 3.0) });
        history.add(Entry { written_at: now - 5, ..entry(now - 4 * DAY_MS, "written late", 3.0) });
        history.add(entry(now, "new", 3.0));
        assert_eq!(history.forget_old(now), vec![8]);
        assert_eq!(history.entries.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), vec!["new", "written late", ""]);
        assert_eq!(history.stats(now).last_14_days[11], 3, "the bars stay");
        assert_eq!(history.stats(now).words, 6);
    }

    #[test]
    fn counts_from_older_versions_are_worked_out_once() {
        let mut history = History { entries: vec![entry(5 * DAY_MS, "one two", 2.0)], ..History::default() };
        history.totals.words = 2;
        history.fill_in();
        history.add(entry(5 * DAY_MS, "three", 2.0));
        assert_eq!(history.stats(5 * DAY_MS).last_14_days[13], 3);
        assert_eq!(history.stats(5 * DAY_MS).languages, vec![("en".to_string(), 2), ("pcm".to_string(), 2)]);
    }

    #[test]
    fn leaves_voice_notes_out_of_your_stats() {
        let mut history = History::default();
        let mut note = entry(0, "someone else talking here", 20.0);
        note.kind = Kind::VoiceNote;
        history.add(note);
        assert_eq!(history.stats(0).words, 0);
        assert_eq!(history.search("").len(), 1);
    }

    #[test]
    fn searches_text_and_app() {
        let mut history = History::default();
        history.add(entry(0, "send the invoice", 2.0));
        assert_eq!(history.search("INVOICE").len(), 1);
        assert_eq!(history.search("slack").len(), 1);
        assert!(history.search("payroll").is_empty());
    }

    #[test]
    fn a_saved_recording_counts_once_it_is_written() {
        let mut history = History::default();
        let mut saved = entry(0, "", 5.0);
        saved.progress = Progress::Waiting;
        saved.recording = Some(9);
        let (mut saved, _) = history.add(saved);
        assert_eq!(history.stats(0).dictations, 0);
        assert_eq!(history.waiting(), vec![saved.id]);
        assert_eq!(history.last_text(), None);

        saved.text = "I don reach".into();
        saved.words = 3;
        saved.progress = Progress::Done;
        history.update(&saved);
        history.update(&saved);
        assert_eq!(history.stats(0).words, 3);
        assert_eq!(history.stats(0).dictations, 1);
        assert_eq!(history.last_text().as_deref(), Some("I don reach"));
        assert_eq!(history.delete(saved.id), Some(9));
    }

    #[test]
    fn reads_history_from_older_versions() {
        let old = r#"{"entries":[{"id":1,"at":5,"kind":"dictation","text":"hi","heard":"hi","languages":["en"],"app":null,"words":1,"seconds":2.0}],"totals":{"words":1,"dictations":1,"seconds":2.0}}"#;
        let history: History = serde_json::from_str(old).unwrap();
        assert_eq!(history.entries[0].progress, Progress::Done);
        assert_eq!(history.entries[0].recording, None);
    }
}
