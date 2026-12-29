//! Live transcription over PlotWeaver's streaming endpoint, so words show up while the
//! person is still talking.

use crate::plotweaver::{plain_keyterms, Plotweaver, NAME};
use crate::{Dictionary, Error, Result, Transcript};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

/// 40 ms of 16 kHz 16-bit mono, the frame size PlotWeaver's stream expects.
const FRAME_BYTES: usize = 1280;
/// How long to wait for the last words after the audio ends, when speech was still going on.
const END_TIMEOUT: Duration = Duration::from_secs(8);
/// How long to wait after the audio ends when nothing was mid-sentence.
const END_GRACE: Duration = Duration::from_millis(1200);

/// What the person sees while talking: the finished sentences and the one still being heard.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveText {
    pub finished: String,
    pub partial: String,
}

impl LiveText {
    pub fn display(&self) -> String {
        match (self.finished.is_empty(), self.partial.is_empty()) {
            (true, _) => self.partial.clone(),
            (false, true) => self.finished.clone(),
            (false, false) => format!("{} {}", self.finished, self.partial),
        }
    }
}

fn stream_url(base_url: &str) -> String {
    let ws = base_url.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    format!("{ws}/transcriptions/stream?sample_rate=16000&encoding=pcm_s16le&endpoint_ms=700&format=smart")
}

/// Streams 16 kHz 16-bit mono PCM from `audio` to PlotWeaver until the sender is dropped,
/// calls `on_text` as words arrive, and returns the whole transcript. If the stream drops or
/// the last sentence never arrives, it returns an error rather than a transcript with words
/// missing, so the caller can transcribe the recording instead.
pub async fn transcribe_live(
    plotweaver: &Plotweaver,
    dictionary: &Dictionary,
    mut audio: mpsc::Receiver<Vec<u8>>,
    on_text: impl Fn(&LiveText),
) -> Result<Transcript> {
    let network = || Error::Network(NAME.into());
    let mut request = stream_url(plotweaver.base_url()).into_client_request().map_err(|_| network())?;
    request
        .headers_mut()
        .insert("X-API-Key", HeaderValue::from_str(plotweaver.key()).map_err(|_| Error::NoPlotweaverKey)?);
    let connecting = tokio::time::Instant::now();
    let (socket, _) = tokio_tungstenite::connect_async(request).await.map_err(|error| match error {
        tokio_tungstenite::tungstenite::Error::Http(response) => {
            Error::from_status(NAME, response.status().as_u16(), "")
        }
        _ => network(),
    })?;
    // On a slow connection the last words take longer to come back.
    let grace = END_GRACE + connecting.elapsed().min(END_TIMEOUT);
    let (mut sink, mut stream) = socket.split();

    let terms = plain_keyterms(dictionary);
    if !terms.is_empty() {
        let configure = serde_json::json!({ "event": "configure", "keyterms": terms, "format": "smart" });
        sink.send(Message::Text(configure.to_string().into())).await.map_err(|_| network())?;
    }

    let mut text = LiveText::default();
    let mut finals: Vec<String> = Vec::new();
    let mut languages: Vec<String> = Vec::new();
    let mut pending = Vec::new();
    let mut speaking = false;
    let mut audio_open = true;
    let mut deadline: Option<tokio::time::Instant> = None;

    loop {
        let wait = async {
            match deadline {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            chunk = audio.recv(), if audio_open => match chunk {
                Some(bytes) => {
                    pending.extend_from_slice(&bytes);
                    let whole = pending.len() - pending.len() % FRAME_BYTES;
                    for frame in pending[..whole].chunks(FRAME_BYTES) {
                        sink.send(Message::Binary(frame.to_vec().into())).await.map_err(|_| network())?;
                    }
                    pending.drain(..whole);
                }
                None => {
                    audio_open = false;
                    if !pending.is_empty() {
                        sink.send(Message::Binary(std::mem::take(&mut pending).into())).await.map_err(|_| network())?;
                    }
                    let end = serde_json::json!({ "event": "end" }).to_string();
                    sink.send(Message::Text(end.into())).await.map_err(|_| network())?;
                    deadline = Some(tokio::time::Instant::now() + if speaking { END_TIMEOUT.max(grace) } else { grace });
                }
            },
            message = stream.next() => {
                let message = match message {
                    Some(Ok(message)) => message,
                    // Closing after the audio ended is normal. Closing before means words are missing.
                    _ if audio_open || speaking => return Err(network()),
                    _ => break,
                };
                let Message::Text(body) = message else { continue };
                let Ok(event) = serde_json::from_str::<serde_json::Value>(&body) else { continue };
                match event["event"].as_str() {
                    Some("speech_started") => speaking = true,
                    Some("partial") => {
                        speaking = true;
                        text.partial = event["text"].as_str().unwrap_or_default().trim().to_owned();
                        on_text(&text);
                    }
                    Some("final") => {
                        speaking = false;
                        let words = event["text"].as_str().unwrap_or_default().trim().to_owned();
                        let heard = event["languages"]
                            .as_array()
                            .map(|list| list.iter().filter_map(|l| l.as_str().map(str::to_owned)).collect::<Vec<_>>())
                            .unwrap_or_default();
                        for code in heard.into_iter().chain(event["language"].as_str().map(str::to_owned)) {
                            if !languages.contains(&code) {
                                languages.push(code);
                            }
                        }
                        if !words.is_empty() {
                            finals.push(words);
                        }
                        text = LiveText { finished: finals.join(" "), partial: String::new() };
                        on_text(&text);
                        if !audio_open {
                            deadline = Some(tokio::time::Instant::now() + grace);
                        }
                    }
                    Some("error") => {
                        let message = event["message"].as_str().unwrap_or("the live stream stopped").to_owned();
                        return Err(Error::service(NAME, message));
                    }
                    _ => {}
                }
            }
            // The last sentence never came back whole, so the recording is the safer source.
            _ = wait => {
                if speaking {
                    return Err(network());
                }
                break
            }
        }
    }
    let _ = sink.close().await;

    let main = languages.first().cloned();
    Ok(Transcript { text: dictionary.correct(finals.join(" ").trim()), main, languages })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_the_stream_url() {
        assert_eq!(
            stream_url("https://api.plotweaver.app/v1"),
            "wss://api.plotweaver.app/v1/transcriptions/stream?sample_rate=16000&encoding=pcm_s16le&endpoint_ms=700&format=smart"
        );
    }

    #[test]
    fn shows_finished_words_then_the_partial() {
        let text = LiveText { finished: "abeg send am".into(), partial: "before four".into() };
        assert_eq!(text.display(), "abeg send am before four");
    }
}
