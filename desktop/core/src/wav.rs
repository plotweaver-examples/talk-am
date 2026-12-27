pub const SAMPLE_RATE: u32 = 16_000;

/// Turns microphone audio into 16 kHz, 16-bit samples as it arrives. It averages the input
/// samples that fall in each output sample, which is enough for speech, and carries what is
/// left of one piece of audio into the next, so nothing is lost where two pieces meet.
#[derive(Debug, Clone)]
pub struct Resampler {
    ratio: f64,
    /// Input samples still needed before the next output sample is complete.
    left: f64,
    sum: f32,
    count: u32,
}

impl Resampler {
    pub fn new(from: u32) -> Self {
        let ratio = (from as f64 / SAMPLE_RATE as f64).max(f64::MIN_POSITIVE);
        Self { ratio, left: ratio, sum: 0.0, count: 0 }
    }

    pub fn push(&mut self, input: impl IntoIterator<Item = f32>, out: &mut Vec<i16>) {
        for sample in input {
            self.sum += sample;
            self.count += 1;
            self.left -= 1.0;
            // Below 16 kHz one input sample fills more than one output sample.
            while self.left <= 1e-9 {
                if self.count > 0 {
                    let mean = self.sum / self.count as f32;
                    out.push((mean.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
                } else {
                    out.push((sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16);
                }
                self.sum = 0.0;
                self.count = 0;
                self.left += self.ratio;
            }
        }
    }
}

/// 16-bit mono PCM WAV at 16 kHz, the format PlotWeaver's transcription takes.
pub fn encode_wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    out.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(&pcm_bytes(samples));
    out
}

pub fn pcm_bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

/// Reads back what `pcm_bytes` wrote. An odd last byte, from a write cut short, is dropped.
pub fn pcm_samples(bytes: &[u8]) -> Vec<i16> {
    bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect()
}

/// Cuts a long recording into parts of at most `max` samples, at the quietest moment near the
/// end of each part, so no word is cut in two.
pub fn split_at_pauses(samples: &[i16], max: usize) -> Vec<&[i16]> {
    const QUIET: usize = SAMPLE_RATE as usize / 5;
    const STEP: usize = SAMPLE_RATE as usize / 20;
    let mut parts = Vec::new();
    let mut rest = samples;
    while rest.len() > max {
        let from = max - (max / 4).max(QUIET).min(max);
        let loudness = |at: usize| rest[at..at + QUIET].iter().map(|s| s.unsigned_abs() as u64).sum::<u64>();
        let cut = (from..=max.saturating_sub(QUIET)).step_by(STEP).min_by_key(|at| loudness(*at)).map_or(max, |at| at + QUIET / 2);
        let cut = cut.clamp(1, max);
        parts.push(&rest[..cut]);
        rest = &rest[cut..];
    }
    parts.push(rest);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resample(input: &[f32], from: u32, piece: usize) -> Vec<i16> {
        let mut resampler = Resampler::new(from);
        let mut out = Vec::new();
        for chunk in input.chunks(piece) {
            resampler.push(chunk.iter().copied(), &mut out);
        }
        out
    }

    #[test]
    fn resamples_to_16k_whatever_size_the_pieces_are() {
        for from in [16_000, 44_100, 48_000, 96_000] {
            let input: Vec<f32> = (0..from).map(|i| (i as f32 / from as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5).collect();
            let whole = resample(&input, from, input.len());
            assert!((15_999..=16_000).contains(&whole.len()), "{from}: {}", whole.len());
            assert_eq!(whole, resample(&input, from, 441), "{from}");
        }
    }

    #[test]
    fn an_8k_headset_keeps_its_length() {
        let out = resample(&vec![0.5; 8_000], 8_000, 160);
        assert!((15_998..=16_000).contains(&out.len()), "{}", out.len());
    }

    #[test]
    fn writes_a_wav_header() {
        let wav = encode_wav(&[0; 160]);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 320);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
    }

    #[test]
    fn reads_back_what_was_written() {
        let samples = [0i16, 1, -1, i16::MAX, i16::MIN];
        let mut bytes = pcm_bytes(&samples);
        assert_eq!(pcm_samples(&bytes), samples);
        bytes.push(7);
        assert_eq!(pcm_samples(&bytes), samples);
    }

    #[test]
    fn splits_in_the_pause_and_keeps_every_sample() {
        let second = SAMPLE_RATE as usize;
        let mut samples = vec![8_000i16; second * 25];
        samples[second * 9..second * 9 + second / 2].fill(0);
        let parts = split_at_pauses(&samples, second * 10);
        assert!((second * 9..second * 10).contains(&parts[0].len()), "{}", parts[0].len());
        assert_eq!(parts.iter().map(|p| p.len()).sum::<usize>(), samples.len());
        assert!(parts.iter().all(|p| p.len() <= second * 10));
        assert_eq!(split_at_pauses(&samples[..second], second * 10).len(), 1);
    }
}
