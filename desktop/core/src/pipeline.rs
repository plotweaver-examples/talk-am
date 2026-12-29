use crate::languages::label_for;
use crate::plotweaver::chunks;
use crate::prompts::prompts;
use crate::{match_command, match_snippet, Dictionary, Error, Language, Model, Plotweaver, Result, SavedCommand, Snippet, Style, Transcript, WriteIn};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Speech longer than this many characters, about four minutes, is written part by part, so a
/// long dictation never runs out of room in one reply.
const WRITE_PART_CHARS: usize = 3500;

/// How much the writing model may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cleanup {
    /// The words as heard. No writing model is used.
    Exact,
    /// Fillers and false starts out, punctuation in, meaning untouched.
    #[default]
    Clean,
    /// Grammar fixed and sentences made smooth as well.
    Polished,
}

#[derive(Default)]
pub struct DictationInput {
    /// 16 kHz mono sound.
    pub audio: Vec<i16>,
    /// A transcript already made, such as by live transcription. Skips transcribing `audio`.
    pub heard: Option<Transcript>,
    pub write_in: WriteIn,
    pub dictionary: Dictionary,
    pub snippets: Vec<Snippet>,
    pub style: Style,
    pub cleanup: Cleanup,
}

#[derive(Debug, Clone, Serialize)]
pub struct Dictation {
    pub text: String,
    pub heard: String,
    pub languages: Vec<String>,
    pub write_in: WriteIn,
    pub style: Style,
    /// The trigger, when the speech was a snippet.
    pub snippet: Option<String>,
    /// The text with its formatting, when it was a snippet that has any.
    pub html: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Command {
    pub text: String,
    pub instruction: String,
    pub languages: Vec<String>,
}

fn heard_line(languages: &[String]) -> String {
    let labels: Vec<String> = languages.iter().map(|c| label_for(c)).collect();
    format!("Languages heard: {}", if labels.is_empty() { "not reported".into() } else { labels.join(", ") })
}

fn system(parts: &[Option<&str>], words: &[String]) -> String {
    let mut out: Vec<String> = parts.iter().flatten().map(|p| p.to_string()).collect();
    let words: Vec<&str> = words.iter().map(|w| w.trim()).filter(|w| !w.is_empty()).collect();
    if !words.is_empty() {
        out.push(format!("{} {}.", prompts().spelling, words.join(", ")));
    }
    out.join("\n\n")
}

/// PlotWeaver hears the speech, mixed languages and all, and the model writes what was meant.
/// For another language, PlotWeaver translates: into English as a guide for the model, and
/// from clean English into the Nigerian language asked for.
pub async fn dictate(input: DictationInput, plotweaver: &Plotweaver, model: &Model) -> Result<Dictation> {
    let heard = match input.heard {
        Some(heard) if !heard.text.is_empty() => heard,
        _ => plotweaver.transcribe(&input.audio, &input.dictionary).await?,
    };
    if heard.text.is_empty() {
        return Err(Error::NothingHeard);
    }
    let done = |text: String, snippet: Option<String>| Dictation {
        text,
        heard: heard.text.clone(),
        languages: heard.languages.clone(),
        write_in: input.write_in,
        style: input.style,
        snippet,
        html: None,
    };
    if let Some(snippet) = match_snippet(&heard.text, &input.snippets) {
        return Ok(Dictation { html: snippet.html(), ..done(snippet.plain(), Some(snippet.trigger.clone())) });
    }
    let model = if input.cleanup == Cleanup::Exact { &Model::None } else { model };

    let p = prompts();
    let style = input.style.instruction();
    let polish = (input.cleanup == Cleanup::Polished).then_some(p.polish.as_str());
    let words = input.dictionary.in_speech(&heard.text);
    let parts = chunks(&heard.text, WRITE_PART_CHARS);
    let speech = |part: &str| format!("{}\n\n<speech>\n{part}\n</speech>", heard_line(&heard.languages));
    let only = (heard.languages.len() == 1).then(|| heard.languages[0].as_str());

    let tidy = || async {
        if model.is_none() {
            return Ok(heard.text.clone());
        }
        let instructions = system(&[Some(&p.rules), Some(&p.keep_mix), style, polish], &words);
        let mut written = Vec::new();
        for part in &parts {
            written.push(or_as_heard(model.complete(&instructions, &speech(part)).await, part)?);
        }
        Ok(written.join(BETWEEN_PARTS))
    };

    let english = || async {
        if only == Some("en") {
            return tidy().await;
        }
        let main = heard.main.as_deref().and_then(Language::from_code).filter(|l| *l != Language::En);
        let instructions = system(&[Some(&p.rules), Some(&p.english), style, polish], &words);
        let mut written = Vec::new();
        for part in &parts {
            let translation = match main {
                Some(source) => match plotweaver.translate(part, source, Language::En).await {
                    Ok(translation) => Some(translation),
                    // Without a model the translation is the result, so it can't be skipped.
                    Err(error) if model.is_none() => return Err(error),
                    Err(_) => None,
                },
                None => None,
            };
            if model.is_none() {
                written.push(translation.unwrap_or_else(|| part.clone()));
                continue;
            }
            let prompt = match &translation {
                Some(t) => format!("{}\n\n<machine_translation>\n{t}\n</machine_translation>\n\n{}", speech(part), p.guide),
                None => speech(part),
            };
            written.push(or_as_heard(model.complete(&instructions, &prompt).await, translation.as_deref().unwrap_or(part))?);
        }
        Ok(written.join(BETWEEN_PARTS))
    };

    let text = match input.write_in.language() {
        None => tidy().await?,
        Some(target) if only == Some(target.code()) => tidy().await?,
        Some(Language::En) => english().await?,
        Some(target) => plotweaver.translate(&english().await?, Language::En, target).await?,
    };
    Ok(done(text, None))
}

/// Parts of one long dictation start new paragraphs.
const BETWEEN_PARTS: &str = "\n\n";

/// A reply with its end missing is worse than untidied words, so the words are used as heard.
/// So is one that is far longer than the speech: the model answered it instead of writing it.
fn or_as_heard(reply: Result<String>, heard: &str) -> Result<String> {
    let count = |text: &str| text.split_whitespace().count();
    match reply {
        Err(error) if Model::was_cut_off(&error) => Ok(heard.to_owned()),
        Ok(text) if text.trim().is_empty() || count(&text) > count(heard) * 2 + 15 => Ok(heard.to_owned()),
        other => other,
    }
}

#[derive(Deserialize)]
struct CommandReply {
    translate_from: Option<String>,
    translate_to: Option<String>,
    text: Option<String>,
}

fn json_in<T: DeserializeOwned>(reply: &str) -> Option<T> {
    let start = reply.find('{')?;
    let end = reply.rfind('}')?;
    serde_json::from_str(&reply[start..=end]).ok()
}

#[derive(Default)]
pub struct CommandInput {
    pub audio: Vec<i16>,
    /// The instruction, when it is known already: from live speech, or a saved command.
    pub heard: Option<Transcript>,
    pub selection: Option<String>,
    pub dictionary: Dictionary,
    /// Commands that can be run by saying their name.
    pub saved: Vec<SavedCommand>,
}

/// Applies a spoken instruction to the selected text, or writes what the instruction asks for.
/// Translations into Nigerian languages go to PlotWeaver.
pub async fn command(input: CommandInput, plotweaver: &Plotweaver, model: &Model) -> Result<Command> {
    if model.is_none() {
        return Err(Error::service("Command mode", "it needs a model. Choose one in Settings."));
    }
    let mut heard = match input.heard {
        Some(heard) if !heard.text.is_empty() => heard,
        _ => plotweaver.transcribe(&input.audio, &input.dictionary).await?,
    };
    if heard.text.is_empty() {
        return Err(Error::NothingHeard);
    }
    if let Some(saved) = match_command(&heard.text, &input.saved) {
        heard.text.clone_from(&saved.instruction);
    }
    let selected = input.selection.filter(|s| !s.trim().is_empty());
    let words = input.dictionary.in_speech(&format!("{} {}", heard.text, selected.as_deref().unwrap_or_default()));
    let prompt = match &selected {
        Some(text) => format!("Instruction: {}\n\n<selected_text>\n{text}\n</selected_text>", heard.text),
        None => format!("Instruction: {}\n\nNothing is selected.", heard.text),
    };
    let reply = model.complete(&system(&[Some(&prompts().command)], &words), &prompt).await?;

    let text = match json_in::<CommandReply>(&reply) {
        Some(CommandReply { translate_to: Some(to), translate_from, .. }) if selected.is_some() => {
            let target = Language::from_code(&to);
            let source = translate_from.as_deref().and_then(Language::from_code).unwrap_or(Language::En);
            match target {
                Some(target) => plotweaver.translate(selected.as_deref().unwrap_or_default(), source, target).await?,
                None => reply,
            }
        }
        Some(CommandReply { text: Some(text), .. }) if !text.trim().is_empty() => text.trim().to_owned(),
        _ => reply,
    };
    Ok(Command { text, instruction: heard.text, languages: heard.languages })
}

/// How much of a document goes to the model with each dictation.
const CONTEXT_CHARS: usize = 6000;

#[derive(Default)]
pub struct DocumentInput {
    pub audio: Vec<i16>,
    pub heard: Option<Transcript>,
    pub write_in: WriteIn,
    pub dictionary: Dictionary,
    pub snippets: Vec<Snippet>,
    pub style: Style,
    pub title: String,
    /// The document as it is now, for context and for edits.
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replacement {
    pub find: String,
    pub with: String,
}

/// What one dictation does to a document: name it, add to it, change what is there, or all three.
#[derive(Debug, Clone, Serialize)]
pub struct DocumentChange {
    pub title: Option<String>,
    pub insert: String,
    pub replace: Vec<Replacement>,
    pub heard: String,
    pub languages: Vec<String>,
}

#[derive(Deserialize)]
struct DocumentReply {
    title: Option<String>,
    insert: Option<String>,
    replace: Option<Vec<Replacement>>,
}

fn tail(text: &str, max: usize) -> &str {
    let count = text.chars().count();
    if count <= max {
        return text;
    }
    let start = text.char_indices().nth(count - max).map_or(0, |(i, _)| i);
    &text[start..]
}

/// Writes speech into a document with the document in view, so the model can tell a title or
/// an edit from content, keep names consistent and continue where the writing left off.
/// Without a model it adds the words as heard.
pub async fn write_document(input: DocumentInput, plotweaver: &Plotweaver, model: &Model) -> Result<DocumentChange> {
    let heard = match input.heard {
        Some(heard) if !heard.text.is_empty() => heard,
        _ => plotweaver.transcribe(&input.audio, &input.dictionary).await?,
    };
    if heard.text.is_empty() {
        return Err(Error::NothingHeard);
    }
    let change = |title: Option<String>, insert: String, replace: Vec<Replacement>| DocumentChange {
        title,
        insert,
        replace,
        heard: heard.text.clone(),
        languages: heard.languages.clone(),
    };
    if let Some(snippet) = match_snippet(&heard.text, &input.snippets) {
        return Ok(change(None, snippet.text.clone(), Vec::new()));
    }
    if model.is_none() {
        let dictation = DictationInput {
            audio: Vec::new(),
            heard: Some(heard.clone()),
            write_in: input.write_in,
            dictionary: input.dictionary,
            snippets: Vec::new(),
            style: input.style,
            cleanup: Cleanup::Clean,
        };
        let text = dictate(dictation, plotweaver, model).await?.text;
        return Ok(change(None, text, Vec::new()));
    }

    let p = prompts();
    let words = input.dictionary.in_speech(&heard.text);
    let only = (heard.languages.len() == 1).then(|| heard.languages[0].as_str());
    let target = input.write_in.language().filter(|l| only != Some(l.code()));
    let (language, translate_to) = match target {
        None => (&p.keep_mix, None),
        Some(Language::En) => (&p.english, None),
        Some(other) => (&p.english, Some(other)),
    };
    let source = heard.main.as_deref().and_then(Language::from_code).filter(|l| target.is_some() && *l != Language::En);
    let instructions = system(&[Some(&p.rules), Some(language), input.style.instruction(), Some(&p.document)], &words);

    let mut title = input.title.trim().to_owned();
    let mut new_title = None;
    let mut inserted: Vec<String> = Vec::new();
    let mut replace: Vec<Replacement> = Vec::new();
    for part in chunks(&heard.text, WRITE_PART_CHARS) {
        // Each part sees what the parts before it wrote, so it can carry on from there.
        let so_far = [std::slice::from_ref(&input.body), &inserted].concat().join(BETWEEN_PARTS);
        let mut prompt = format!(
            "<document_title>{}</document_title>\n\n<document>\n{}\n</document>\n\n{}\n\n<speech>\n{part}\n</speech>",
            if title.is_empty() { "none yet" } else { &title },
            tail(&so_far, CONTEXT_CHARS),
            heard_line(&heard.languages),
        );
        let guide = match source {
            Some(source) => plotweaver.translate(&part, source, Language::En).await.ok(),
            None => None,
        };
        if let Some(guide) = &guide {
            prompt.push_str(&format!("\n\n<machine_translation>\n{guide}\n</machine_translation>\n\n{}", p.guide));
        }
        let reply = match model.complete(&instructions, &prompt).await {
            Err(error) if Model::was_cut_off(&error) => part.clone(),
            reply => reply?,
        };

        let insert = match json_in::<DocumentReply>(&reply) {
            Some(parsed) => {
                if let Some(name) = parsed.title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()) {
                    title.clone_from(&name);
                    new_title = Some(name);
                }
                for change in parsed.replace.unwrap_or_default().into_iter().filter(|r| !r.find.is_empty()) {
                    // Newest text first: "delete that" means what was just said.
                    match inserted.iter_mut().rev().find(|text| text.contains(&change.find)) {
                        Some(text) => *text = text.replacen(&change.find, &change.with, 1),
                        None if input.body.contains(&change.find) => replace.push(change),
                        None => {}
                    }
                }
                parsed.insert.unwrap_or_default().trim().to_owned()
            }
            // A broken reply must never end up in the document. The words as heard are safe.
            None if reply.trim_start().starts_with(['{', '`']) => part.clone(),
            None => reply.trim().to_owned(),
        };
        let insert = match translate_to {
            Some(language) if !insert.is_empty() => plotweaver.translate(&insert, Language::En, language).await?,
            _ => insert,
        };
        if !insert.is_empty() {
            inserted.push(insert);
        }
    }
    Ok(change(new_title, inserted.join(BETWEEN_PARTS), replace))
}
