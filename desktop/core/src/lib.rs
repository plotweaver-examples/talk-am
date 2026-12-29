//! The Talk Am dictation engine.
//!
//! PlotWeaver hears the speech, with English, Pidgin, Yorùbá, Hausa and Igbo mixed in one
//! sentence. A language model of the user's choice turns it into the text they meant to
//! write, and PlotWeaver translates when they want it in another Nigerian language.

mod error;
mod languages;
mod live;
mod model;
mod ogg;
mod pipeline;
mod plotweaver;
mod prompts;
mod snippets;
mod speech;
mod styles;
mod wav;
mod words;

pub use error::Error;
pub use languages::{Language, WriteIn};
pub use live::{transcribe_live, LiveText};
pub use model::{list_models, Model, Provider, PROVIDERS};
pub use ogg::encode_ogg;
pub use pipeline::{
    command, dictate, write_document, Cleanup, Command, CommandInput, Dictation, DictationInput, DocumentChange, DocumentInput, Replacement,
};
pub use plotweaver::{Plotweaver, Transcript, Usage};
pub use speech::{guess_language, read_aloud, READ_LIMIT};
pub use snippets::{match_command, match_snippet, SavedCommand, Snippet};
pub use styles::{is_blocked, place, style_for_app, AppStyle, Style};
pub use words::{corrections, Dictionary, Learned};
pub use wav::{encode_wav, pcm_bytes, pcm_samples, split_at_pauses, Resampler, SAMPLE_RATE};

pub type Result<T> = std::result::Result<T, Error>;
