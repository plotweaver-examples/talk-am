//! Reporting a problem. The report is a file on this computer that holds only what the person
//! ticked. Talk Am has no server to send it to, so nothing leaves until they share it.

use crate::history::Entry;
use crate::recordings::Recordings;
use serde::Deserialize;
use std::io::{Cursor, Write};
use talkam_core::encode_wav;
use zip::write::SimpleFileOptions;

/// One dictation the person chose to include, and which parts of it.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Include {
    pub id: u64,
    pub text: bool,
    pub sound: bool,
}

/// What the report says about the app itself. No keys, names, dictionary or snippets.
pub struct About {
    pub version: String,
    pub system: String,
    pub settings: String,
}

/// The words of the report, as the person sees them before saving it.
pub fn describe(what_happened: &str, about: &About, entries: &[Entry], include: &[Include]) -> String {
    let mut out = format!(
        "Talk Am problem report\n\nWhat happened\n{}\n\nTalk Am {} on {}\n{}\n",
        what_happened.trim(),
        about.version,
        about.system,
        about.settings,
    );
    for (n, (entry, chosen)) in chosen(entries, include).enumerate() {
        out.push_str(&format!("\nDictation {}\nLength: {:.0} seconds. Languages heard: {}.\n", n + 1, entry.seconds, entry.languages.join(", ")));
        if let Some(problem) = &entry.problem {
            out.push_str(&format!("Problem: {problem}\n"));
        }
        if chosen.text {
            out.push_str(&format!("What was heard: {}\nWhat was written: {}\n", entry.heard, entry.text));
        }
        if chosen.sound {
            out.push_str(&format!("Sound: dictation-{}.wav\n", n + 1));
        }
    }
    out
}

fn chosen<'a>(entries: &'a [Entry], include: &'a [Include]) -> impl Iterator<Item = (&'a Entry, Include)> {
    include.iter().filter(|i| i.text || i.sound).filter_map(|i| entries.iter().find(|e| e.id == i.id).map(|e| (e, *i)))
}

/// The report as a zip file.
pub fn pack(words: &str, entries: &[Entry], include: &[Include], recordings: &Recordings) -> Result<Vec<u8>, String> {
    let wrong = |_| "Could not make the report.".to_string();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("report.txt", options).map_err(wrong)?;
    zip.write_all(words.as_bytes()).map_err(|_| "Could not make the report.".to_string())?;
    for (n, (entry, chosen)) in chosen(entries, include).enumerate() {
        let Some(samples) = entry.recording.filter(|_| chosen.sound).and_then(|id| recordings.samples(id)) else { continue };
        zip.start_file(format!("dictation-{}.wav", n + 1), options).map_err(wrong)?;
        zip.write_all(&encode_wav(&samples)).map_err(|_| "Could not make the report.".to_string())?;
    }
    Ok(zip.finish().map_err(wrong)?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recordings::tests::{meta, temporary};
    use std::io::Read;

    #[test]
    fn holds_only_what_was_ticked() {
        let recordings = Recordings::new(temporary("report"));
        recordings.start(&meta(5)).unwrap().add(&[1, 2, 3]).unwrap();
        let entry = |id, text: &str| Entry { id, text: text.into(), heard: format!("heard {text}"), recording: Some(5), ..Entry::default() };
        let entries = vec![entry(1, "private words"), entry(2, "shared words"), entry(3, "only sound")];
        let include = [
            Include { id: 1, text: false, sound: false },
            Include { id: 2, text: true, sound: false },
            Include { id: 3, text: false, sound: true },
        ];
        let about = About { version: "0.3.0".into(), system: "macos".into(), settings: "Data saver: off".into() };
        let words = describe("It typed twice", &about, &entries, &include);
        assert!(words.contains("It typed twice") && words.contains("shared words"));
        assert!(!words.contains("private") && !words.contains("only sound"));

        let file = pack(&words, &entries, &include, &recordings).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(file)).unwrap();
        let names: Vec<String> = zip.file_names().map(str::to_owned).collect();
        assert_eq!(names, vec!["report.txt", "dictation-2.wav"]);
        let mut text = String::new();
        zip.by_name("report.txt").unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, words);
    }
}
