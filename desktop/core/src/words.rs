//! Choosing which dictionary words the writing model needs to see.

/// Up to this many words, the model is shown the whole dictionary.
const SHOW_ALL: usize = 60;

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

/// The dictionary words that were said, or that something said looks like. A big dictionary
/// would otherwise make every dictation slower and dearer.
pub fn words_in_speech(speech: &str, dictionary: &[String]) -> Vec<String> {
    if dictionary.len() <= SHOW_ALL {
        return dictionary.to_vec();
    }
    let said: Vec<&str> = speech.split_whitespace().collect();
    dictionary
        .iter()
        .filter(|word| {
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
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dictionary(extra: &[&str]) -> Vec<String> {
        (0..200).map(|i| format!("Placeholder{i}xyz")).chain(extra.iter().map(|w| w.to_string())).collect()
    }

    #[test]
    fn a_small_dictionary_is_shown_whole() {
        let words = vec!["Adaeze".to_string(), "Paystack".into()];
        assert_eq!(words_in_speech("nothing like them", &words), words);
    }

    #[test]
    fn finds_names_even_when_heard_wrongly() {
        let words = dictionary(&["Adaeze", "Oluwanishola", "Federal University of Technology"]);
        let found = words_in_speech("send am to ada eze and oluwa nishola abeg", &words);
        assert_eq!(found, vec!["Adaeze", "Oluwanishola"]);
        assert_eq!(
            words_in_speech("I went to federal university of technology", &words),
            vec!["Federal University of Technology"]
        );
        assert!(words_in_speech("good morning", &words).is_empty());
    }
}
