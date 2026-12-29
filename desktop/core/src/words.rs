//! The person's dictionary: words to spell their way, and how some of them sound.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Up to this many words, the model is shown the whole dictionary.
const SHOW_ALL: usize = 60;

/// Words to always spell this way. A word can also carry how it is heard when it is heard
/// wrongly, such as "olu wa ni shola" for Oluwanishola.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Dictionary {
    pub words: Vec<String>,
    /// The word, and the ways it sounds.
    pub sounds: BTreeMap<String, Vec<String>>,
}

impl From<Vec<String>> for Dictionary {
    fn from(words: Vec<String>) -> Self {
        Self { words, sounds: BTreeMap::new() }
    }
}

impl Dictionary {
    fn sounds_of(&self, word: &str) -> &[String] {
        self.sounds.get(word).map_or(&[], Vec::as_slice)
    }

    /// Puts the person's spelling wherever something was heard the way they said it would be.
    /// Works on whole words only, and the longest match goes first.
    pub fn correct(&self, heard: &str) -> String {
        let mut rules: Vec<(Vec<String>, &str)> = self
            .words
            .iter()
            .flat_map(|word| self.sounds_of(word).iter().map(move |sound| (said(sound), word.as_str())))
            .filter(|(sound, _)| !sound.is_empty())
            .collect();
        if rules.is_empty() {
            return heard.to_owned();
        }
        rules.sort_by_key(|(sound, _)| std::cmp::Reverse(sound.len()));

        let pieces = pieces(heard);
        let mut out = String::with_capacity(heard.len());
        let mut i = 0;
        while i < pieces.len() {
            let found = pieces[i].is_word.then(|| rules.iter().find_map(|(sound, word)| Some((match_at(&pieces, i, sound)?, *word)))).flatten();
            match found {
                Some((end, word)) => {
                    out.push_str(word);
                    i = end;
                }
                None => {
                    out.push_str(pieces[i].text);
                    i += 1;
                }
            }
        }
        out
    }

    /// The dictionary words that were said, or that something said looks like. A big dictionary
    /// would otherwise make every dictation slower and dearer.
    pub fn in_speech(&self, speech: &str) -> Vec<String> {
        if self.words.len() <= SHOW_ALL {
            return self.words.clone();
        }
        let said: Vec<&str> = speech.split_whitespace().collect();
        self.words
            .iter()
            .filter(|word| looks_said(word, &said) || self.sounds_of(word).iter().any(|sound| looks_said(sound, &said)))
            .cloned()
            .collect()
    }
}

struct Piece<'a> {
    text: &'a str,
    is_word: bool,
}

/// Cuts text into words and what is between them, without losing a character. Tone marks that
/// are written as separate characters belong to the word.
fn pieces(text: &str) -> Vec<Piece<'_>> {
    let in_word = |c: char| c.is_alphanumeric() || matches!(c, '\u{0300}'..='\u{036f}' | '\'' | '’');
    let mut out = Vec::new();
    let mut start = 0;
    let mut current: Option<bool> = None;
    for (i, c) in text.char_indices() {
        let kind = in_word(c);
        if current.is_some_and(|now| now != kind) {
            out.push(Piece { text: &text[start..i], is_word: !kind });
            start = i;
        }
        current = Some(kind);
    }
    if let Some(kind) = current {
        out.push(Piece { text: &text[start..], is_word: kind });
    }
    out
}

fn said(sound: &str) -> Vec<String> {
    pieces(sound).iter().filter(|p| p.is_word).map(|p| p.text.to_lowercase()).collect()
}

/// Whether the words of `sound` start at `from` with only spaces or hyphens between them.
/// Returns the piece after them.
fn match_at(pieces: &[Piece], from: usize, sound: &[String]) -> Option<usize> {
    let mut at = from;
    for (n, word) in sound.iter().enumerate() {
        if n > 0 {
            let gap = pieces.get(at)?;
            if gap.is_word || !gap.text.chars().all(|c| c == ' ' || c == '-') {
                return None;
            }
            at += 1;
        }
        let piece = pieces.get(at)?;
        if !piece.is_word || piece.text.to_lowercase() != *word {
            return None;
        }
        at += 1;
    }
    Some(at)
}

fn letters(value: &str) -> Vec<char> {
    value.chars().flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric()).collect()
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (corner + usize::from(x != y)).min(above + 1).min(row[j] + 1);
            corner = above;
        }
    }
    row[b.len()]
}

fn looks_said(word: &str, said: &[&str]) -> bool {
    let target = letters(word);
    let span = word.split_whitespace().count().max(1);
    // A name is often heard as one word more or less than it is written with.
    !target.is_empty()
        && (span.saturating_sub(1).max(1)..=span + 1).any(|size| {
            said.windows(size).any(|window| {
                let heard = letters(&window.concat());
                let allowed = target.len() / 3;
                heard.len().abs_diff(target.len()) <= allowed && distance(&heard, &target) <= allowed
            })
        })
}

/// A word the person fixed by hand, which Talk Am can offer to remember.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Learned {
    pub word: String,
    /// What had been written instead, when it is safe to always replace.
    pub heard: Option<String>,
}

/// Texts further apart than this were rewritten, not corrected.
const MOST_CHANGED_WORDS: usize = 400;
const MOST_OFFERS: usize = 3;

/// Finds names and spellings the person fixed. Ordinary rewording is left alone, because
/// remembering "sent" for "send" would spoil later dictations.
pub fn corrections(before: &str, after: &str, dictionary: &Dictionary) -> Vec<Learned> {
    let words = |text: &str| -> Vec<String> { pieces(text).iter().filter(|p| p.is_word).map(|p| p.text.to_owned()).collect() };
    let (old, new) = (words(before), words(after));
    let same_start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let same_end = old[same_start..].iter().rev().zip(new[same_start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let old = &old[same_start..old.len() - same_end];
    let new = &new[same_start..new.len() - same_end];
    if old.len().max(new.len()) > MOST_CHANGED_WORDS {
        return Vec::new();
    }
    let mut found: Vec<Learned> = Vec::new();
    for (was, now) in changed_runs(old, new) {
        // One name fixed at a time: "Ada Eze" to "Adaeze", or "Olushola" to "Olúṣọlá".
        if was.is_empty() || now.is_empty() || was.len() > 5 || now.len() > 3 {
            continue;
        }
        let (was, now) = (was.join(" "), now.join(" "));
        let name_like = now.chars().any(char::is_uppercase) || !now.is_ascii();
        let (a, b) = (letters(&was), letters(&now));
        if !name_like || b.len() < 2 || dictionary.words.contains(&now) {
            continue;
        }
        // The same letters in another case is a choice for this one sentence, not a spelling.
        if was.to_lowercase() == now.to_lowercase() || distance(&a, &b) * 2 > a.len().max(b.len()) {
            continue;
        }
        let was_a_name = was.split(' ').all(|w| w.chars().next().is_some_and(char::is_uppercase));
        let learned = Learned { heard: was_a_name.then_some(was), word: now };
        if !found.contains(&learned) {
            found.push(learned);
        }
    }
    found.truncate(MOST_OFFERS);
    found
}

/// The stretches where two word lists differ, from their longest common subsequence.
fn changed_runs<'a>(old: &'a [String], new: &'a [String]) -> Vec<(&'a [String], &'a [String])> {
    let mut length = vec![vec![0u16; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            length[i][j] = if old[i] == new[j] { length[i + 1][j + 1] + 1 } else { length[i + 1][j].max(length[i][j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut runs = Vec::new();
    while i < old.len() || j < new.len() {
        let (from_i, from_j) = (i, j);
        while !(i < old.len() && j < new.len() && old[i] == new[j]) && (i < old.len() || j < new.len()) {
            if j >= new.len() || (i < old.len() && length[i + 1][j] >= length[i][j + 1]) {
                i += 1;
            } else {
                j += 1;
            }
        }
        if i > from_i || j > from_j {
            runs.push((&old[from_i..i], &new[from_j..j]));
        }
        while i < old.len() && j < new.len() && old[i] == new[j] {
            i += 1;
            j += 1;
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictionary(extra: &[&str]) -> Dictionary {
        (0..200).map(|i| format!("Placeholder{i}xyz")).chain(extra.iter().map(|w| w.to_string())).collect::<Vec<_>>().into()
    }

    fn sounding(word: &str, sounds: &[&str]) -> Dictionary {
        Dictionary {
            words: vec![word.into()],
            sounds: BTreeMap::from([(word.to_string(), sounds.iter().map(|s| s.to_string()).collect())]),
        }
    }

    #[test]
    fn a_small_dictionary_is_shown_whole() {
        let words: Dictionary = vec!["Adaeze".to_string(), "Paystack".into()].into();
        assert_eq!(words.in_speech("nothing like them"), words.words);
    }

    #[test]
    fn finds_names_even_when_heard_wrongly() {
        let words = dictionary(&["Adaeze", "Oluwanishola", "Federal University of Technology"]);
        assert_eq!(words.in_speech("send am to ada eze and oluwa nishola abeg"), vec!["Adaeze", "Oluwanishola"]);
        assert_eq!(words.in_speech("I went to federal university of technology"), vec!["Federal University of Technology"]);
        assert!(words.in_speech("good morning").is_empty());
    }

    #[test]
    fn writes_a_word_that_was_heard_the_way_it_sounds() {
        let words = sounding("Oluwanishola", &["olu wa ni shola", "Oluwa Nishola"]);
        assert_eq!(words.correct("Tell Olu wa ni-shola, abeg."), "Tell Oluwanishola, abeg.");
        assert_eq!(words.correct("oluwa nishola's bag"), "oluwa nishola's bag", "a longer word is another word");
        assert_eq!(words.correct("Oluwa, nishola"), "Oluwa, nishola", "a comma means two things were said");
        assert_eq!(words.correct("Ẹ kú àárọ̀ oluwa nishola"), "Ẹ kú àárọ̀ Oluwanishola");
        assert_eq!(Dictionary::default().correct("  as it was \n"), "  as it was \n");
    }

    #[test]
    fn offers_names_the_person_fixed() {
        let none = Dictionary::default();
        assert_eq!(
            corrections("Send it to Ada Eze today", "Send it to Adaeze today", &none),
            vec![Learned { word: "Adaeze".into(), heard: Some("Ada Eze".into()) }]
        );
        assert_eq!(
            corrections("the osun river", "the Ọ̀ṣun river", &none),
            vec![Learned { word: "Ọ̀ṣun".into(), heard: None }],
            "a lowercase word may be an ordinary one, so it is not replaced everywhere"
        );
        assert!(corrections("Send it to Ada Eze", "Send it to Adaeze", &vec!["Adaeze".to_string()].into()).is_empty());
    }

    #[test]
    fn leaves_ordinary_edits_alone() {
        let none = Dictionary::default();
        assert!(corrections("I send it", "I sent it", &none).is_empty());
        assert!(corrections("we go tomorrow", "We go tomorrow", &none).is_empty(), "only the case changed");
        assert!(corrections("Call Musa", "Call Chidinma", &none).is_empty(), "another person, not a spelling");
        assert!(corrections("one two", "one two three", &none).is_empty());
        assert!(corrections("", "Adaeze", &none).is_empty());
    }
}
