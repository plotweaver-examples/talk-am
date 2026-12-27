use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use talkam_core::{Resampler, SAMPLE_RATE};

/// The longest one recording can be.
pub const MAX_SECONDS: u64 = 20 * 60;
/// How often the thread checks that the microphone is still sending sound.
const CHECK_EVERY: Duration = Duration::from_millis(200);
/// A microphone that has gone this long without sending anything has been unplugged or stopped.
const GONE_AFTER: Duration = Duration::from_millis(1500);
/// Bluetooth microphones can take a moment to send their first sound.
const FIRST_SOUND_WITHIN: Duration = Duration::from_secs(4);

const NOT_ALLOWED: &str = "Talk Am can't use the microphone. Allow it in your system settings.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicEvent {
    /// The microphone went away and this one took over.
    Switched(String),
    /// The microphone went away and no other one works.
    Lost,
}

enum Message {
    Start(Vec<String>, mpsc::Sender<Result<String, String>>),
    Stop(mpsc::Sender<Vec<i16>>),
}

/// What the audio callback shares with the rest of the app.
#[derive(Default)]
struct Shared {
    /// 16 kHz mono, so twenty minutes take 38 MB whatever the microphone's own rate is.
    samples: Mutex<Vec<i16>>,
    level: AtomicU32,
    /// The loudest sample since it was last read.
    peak: AtomicU32,
    failed: AtomicBool,
    /// Counts callbacks, to notice when they stop.
    beats: AtomicU64,
    event: Mutex<Option<MicEvent>>,
}

struct Open {
    /// Held so the microphone stays on; dropping it turns the microphone off.
    _stream: cpal::Stream,
    name: String,
    beats: u64,
    since: Instant,
    heard: bool,
}

/// Records on its own thread, because audio streams can't move between threads on every
/// platform. When the microphone is unplugged it carries on with the next one.
pub struct Recorder {
    tx: mpsc::Sender<Message>,
    shared: Arc<Shared>,
}

impl Recorder {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<Message>();
        let shared = Arc::new(Shared::default());
        let on_thread = shared.clone();
        std::thread::Builder::new().name("talk-am-audio".into()).spawn(move || run(rx, on_thread)).expect("audio thread starts");
        Self { tx, shared }
    }

    /// Starts the first microphone in `preferred` that is connected, or else the computer's
    /// default one. Returns its name.
    pub fn start(&self, preferred: Vec<String>) -> Result<String, String> {
        let (reply, answer) = mpsc::channel();
        self.tx.send(Message::Start(preferred, reply)).map_err(|_| "The microphone stopped working.")?;
        answer.recv().map_err(|_| "The microphone stopped working.".to_string())?
    }

    /// Stops and hands back the whole recording, 16 kHz mono.
    pub fn stop(&self) -> Vec<i16> {
        let (reply, answer) = mpsc::channel();
        if self.tx.send(Message::Stop(reply)).is_err() {
            return Vec::new();
        }
        answer.recv().unwrap_or_default()
    }

    /// The sound recorded since `from`. Moves `from` past what it returns.
    pub fn new_samples(&self, from: &mut usize) -> Vec<i16> {
        let samples = self.shared.samples.lock().unwrap();
        let fresh = samples.get(*from..).map(<[i16]>::to_vec).unwrap_or_default();
        *from += fresh.len();
        fresh
    }

    /// Loudness of the latest audio, 0 to 1, for drawing.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.shared.level.load(Ordering::Relaxed))
    }

    /// The loudest sample since this was last asked, 0 to 1.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.shared.peak.swap(0, Ordering::Relaxed))
    }

    pub fn take_event(&self) -> Option<MicEvent> {
        self.shared.event.lock().unwrap().take()
    }
}

/// The names of the connected microphones, the computer's default first.
pub fn microphones() -> Vec<String> {
    let host = cpal::default_host();
    let default = host.default_input_device().and_then(|d| d.name().ok());
    let mut names: Vec<String> = default.into_iter().collect();
    for name in host.input_devices().into_iter().flatten().filter_map(|d| d.name().ok()) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Puts the microphones in the order to try them: the person's choices, then the default, then
/// whatever else is connected. Leaves out ones that already failed during this recording.
fn order(preferred: &[String], connected: &[String], failed: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in preferred.iter().filter(|p| connected.contains(p)).chain(connected) {
        if !names.contains(name) && !failed.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

fn run(rx: mpsc::Receiver<Message>, shared: Arc<Shared>) {
    let mut open: Option<Open> = None;
    let mut preferred: Vec<String> = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    loop {
        // With the microphone off there is nothing to watch, so this sleeps until asked.
        let message = if open.is_some() {
            match rx.recv_timeout(CHECK_EVERY) {
                Ok(message) => Some(message),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(message) => Some(message),
                Err(_) => return,
            }
        };
        match message {
            Some(Message::Start(names, reply)) => {
                drop(open.take());
                shared.samples.lock().unwrap().clear();
                *shared.event.lock().unwrap() = None;
                shared.peak.store(0, Ordering::Relaxed);
                preferred = names;
                failed.clear();
                let result = open_next(&preferred, &mut failed, &shared);
                let _ = reply.send(match &result {
                    Ok(mic) => Ok(mic.name.clone()),
                    Err(message) => Err(message.clone()),
                });
                open = result.ok();
            }
            Some(Message::Stop(reply)) => {
                drop(open.take());
                shared.level.store(0, Ordering::Relaxed);
                let _ = reply.send(std::mem::take(&mut *shared.samples.lock().unwrap()));
            }
            None => {
                let Some(mic) = open.as_mut() else { continue };
                let beats = shared.beats.load(Ordering::Relaxed);
                if beats != mic.beats {
                    (mic.beats, mic.since, mic.heard) = (beats, Instant::now(), true);
                }
                let patience = if mic.heard { GONE_AFTER } else { FIRST_SOUND_WITHIN };
                if !shared.failed.load(Ordering::Relaxed) && mic.since.elapsed() < patience {
                    continue;
                }
                failed.push(mic.name.clone());
                drop(open.take());
                shared.level.store(0, Ordering::Relaxed);
                open = open_next(&preferred, &mut failed, &shared).ok();
                *shared.event.lock().unwrap() =
                    Some(open.as_ref().map_or(MicEvent::Lost, |mic| MicEvent::Switched(mic.name.clone())));
            }
        }
    }
}

fn open_next(preferred: &[String], failed: &mut Vec<String>, shared: &Arc<Shared>) -> Result<Open, String> {
    let host = cpal::default_host();
    let default = host.default_input_device().and_then(|d| Some((d.name().ok()?, d)));
    let default_name = default.as_ref().map(|(name, _)| name.clone());
    let mut problem = "No microphone found. Plug one in or pick one in your system settings.".to_string();
    // Listing every microphone takes a moment, and the first word is already being said. So the
    // computer's own choice is opened straight away when it is the one wanted.
    if let Some((name, device)) = default.filter(|(name, _)| preferred.first().is_none_or(|first| first == name) && !failed.contains(name)) {
        match open_named(&device, &name, shared) {
            Ok(mic) => return Ok(mic),
            Err(message) => {
                problem = message;
                failed.push(name);
            }
        }
    }
    let devices: Vec<(String, cpal::Device)> =
        host.input_devices().into_iter().flatten().filter_map(|d| Some((d.name().ok()?, d))).collect();
    let mut connected: Vec<String> = default_name.into_iter().collect();
    connected.extend(devices.iter().map(|(name, _)| name.clone()));
    for name in order(preferred, &connected, failed) {
        let Some((_, device)) = devices.iter().find(|(n, _)| *n == name) else { continue };
        match open_named(device, &name, shared) {
            Ok(mic) => return Ok(mic),
            Err(message) => {
                problem = message;
                failed.push(name);
            }
        }
    }
    Err(problem)
}

fn open_named(device: &cpal::Device, name: &str, shared: &Arc<Shared>) -> Result<Open, String> {
    shared.failed.store(false, Ordering::Relaxed);
    let stream = open(device, shared)?;
    let beats = shared.beats.load(Ordering::Relaxed);
    Ok(Open { _stream: stream, name: name.to_owned(), beats, since: Instant::now(), heard: false })
}

fn open(device: &cpal::Device, shared: &Arc<Shared>) -> Result<cpal::Stream, String> {
    let config = device.default_input_config().map_err(|_| NOT_ALLOWED)?;
    let stream_config: cpal::StreamConfig = config.clone().into();
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => build::<f32>(device, &stream_config, shared),
        cpal::SampleFormat::I16 => build::<i16>(device, &stream_config, shared),
        cpal::SampleFormat::U16 => build::<u16>(device, &stream_config, shared),
        cpal::SampleFormat::I32 => build::<i32>(device, &stream_config, shared),
        _ => return Err("This microphone's audio format isn't supported.".into()),
    }
    .map_err(|_| NOT_ALLOWED)?;
    stream.play().map_err(|_| "The microphone would not start.")?;
    Ok(stream)
}

fn build<T>(device: &cpal::Device, config: &cpal::StreamConfig, shared: &Arc<Shared>) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = (config.channels as usize).max(1);
    let limit = SAMPLE_RATE as usize * MAX_SECONDS as usize;
    let mut resampler = Resampler::new(config.sample_rate.0);
    let mut fresh: Vec<i16> = Vec::new();
    let (shared, on_error) = (shared.clone(), shared.clone());
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let mut sum = 0.0f32;
            let mut peak = 0.0f32;
            let mut frames = 0usize;
            fresh.clear();
            let mono = data.chunks(channels).map(|frame| {
                let value = frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / frame.len() as f32;
                sum += value * value;
                peak = peak.max(value.abs());
                frames += 1;
                value
            });
            resampler.push(mono, &mut fresh);
            if frames > 0 {
                let rms = (sum / frames as f32).sqrt();
                shared.level.store((rms * 6.0).min(1.0).to_bits(), Ordering::Relaxed);
                let before = f32::from_bits(shared.peak.load(Ordering::Relaxed));
                shared.peak.store(before.max(peak).to_bits(), Ordering::Relaxed);
            }
            shared.beats.fetch_add(1, Ordering::Relaxed);
            let mut samples = shared.samples.lock().unwrap();
            let room = limit.saturating_sub(samples.len()).min(fresh.len());
            samples.extend_from_slice(&fresh[..room]);
        },
        move |error| {
            eprintln!("microphone error: {error}");
            // A buffer that ran late is a hiccup; anything else means this microphone is gone.
            if matches!(error, cpal::StreamError::DeviceNotAvailable) {
                on_error.failed.store(true, Ordering::Relaxed);
            }
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn tries_the_persons_choices_first() {
        let connected = names(&["Built-in", "Webcam", "Headset"]);
        assert_eq!(order(&names(&["Headset", "Studio"]), &connected, &[]), names(&["Headset", "Built-in", "Webcam"]));
        assert_eq!(order(&[], &connected, &[]), connected);
    }

    #[test]
    fn an_unplugged_microphone_is_not_tried_again() {
        let connected = names(&["Built-in", "Headset"]);
        assert_eq!(order(&names(&["Headset"]), &connected, &names(&["Headset"])), names(&["Built-in"]));
        assert!(order(&[], &names(&["Built-in"]), &names(&["Built-in"])).is_empty());
    }
}
