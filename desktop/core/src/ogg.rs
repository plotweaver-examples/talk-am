//! Compressed sound for people on slow or costly data: Opus speech in an Ogg file, the same
//! kind WhatsApp uses for voice notes. About a tenth of the size of a WAV file.

use crate::SAMPLE_RATE;
use ogg::writing::{PacketWriteEndInfo, PacketWriter};
use std::io::Cursor;
#[expect(clippy::unsafe_removed_from_name, reason = "every use is in a commented unsafe block")]
use unsafe_libopus as opus;

/// Clear for speech, and about 0.18 MB a minute.
const BITS_PER_SECOND: i32 = 24_000;
/// 20 ms at 16 kHz.
const FRAME: usize = 320;
/// Ogg Opus always counts time at 48 kHz.
const TICKS_PER_SAMPLE: u64 = 48_000 / SAMPLE_RATE as u64;
const LARGEST_PACKET: usize = 1500;
/// One second of sound to a page.
const FRAMES_PER_PAGE: usize = 50;

/// Frees the encoder however the function using it ends.
struct Encoder(*mut opus::OpusEncoder);

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: the pointer came from `opus_encoder_create` and is freed only here.
        unsafe { opus::opus_encoder_destroy(self.0) }
    }
}

/// Encodes 16 kHz mono samples as an Ogg Opus file. None when it can't, and then the caller
/// sends the sound uncompressed.
pub fn encode_ogg(samples: &[i16]) -> Option<Vec<u8>> {
    let mut problem = 0;
    // SAFETY: a valid rate, channel count and application, and a live pointer for the error.
    let encoder = unsafe { opus::opus_encoder_create(SAMPLE_RATE as i32, 1, opus::OPUS_APPLICATION_VOIP, &mut problem) };
    if encoder.is_null() || problem != opus::OPUS_OK {
        return None;
    }
    let encoder = Encoder(encoder);
    let mut lookahead = 0i32;
    // SAFETY: the encoder is alive, and each request gets the argument type it is defined with.
    let ready = unsafe {
        opus::opus_encoder_ctl!(encoder.0, opus::OPUS_SET_BITRATE_REQUEST, BITS_PER_SECOND) == opus::OPUS_OK
            && opus::opus_encoder_ctl!(encoder.0, opus::OPUS_GET_LOOKAHEAD_REQUEST, &mut lookahead) == opus::OPUS_OK
    };
    if !ready {
        return None;
    }
    // Sound the decoder drops at the start, so the end needs as much added to come out whole.
    let lookahead = lookahead.max(0) as usize;
    let pre_skip = lookahead as u64 * TICKS_PER_SAMPLE;
    let total = pre_skip + samples.len() as u64 * TICKS_PER_SAMPLE;
    let frames = (samples.len() + lookahead).div_ceil(FRAME).max(1);

    let mut writer = PacketWriter::new(Cursor::new(Vec::with_capacity(samples.len() / 4)));
    let serial = 1;
    let mut head = b"OpusHead\x01\x01".to_vec();
    head.extend((pre_skip as u16).to_le_bytes());
    head.extend(SAMPLE_RATE.to_le_bytes());
    head.extend([0, 0, 0]);
    writer.write_packet(head, serial, PacketWriteEndInfo::EndPage, 0).ok()?;
    let mut tags = b"OpusTags".to_vec();
    tags.extend(7u32.to_le_bytes());
    tags.extend(b"Talk Am");
    tags.extend(0u32.to_le_bytes());
    writer.write_packet(tags, serial, PacketWriteEndInfo::EndPage, 0).ok()?;

    let mut frame = [0i16; FRAME];
    let mut packet = [0u8; LARGEST_PACKET];
    for i in 0..frames {
        let from = (i * FRAME).min(samples.len());
        let sound = &samples[from..(from + FRAME).min(samples.len())];
        frame.fill(0);
        frame[..sound.len()].copy_from_slice(sound);
        // SAFETY: `frame` holds the 320 samples announced, and `packet` the bytes announced.
        let size = unsafe { opus::opus_encode(encoder.0, frame.as_ptr(), FRAME as i32, packet.as_mut_ptr(), packet.len() as i32) };
        let size = usize::try_from(size).ok().filter(|size| *size > 0)?;
        let last = i + 1 == frames;
        let end = if last {
            PacketWriteEndInfo::EndStream
        } else if (i + 1) % FRAMES_PER_PAGE == 0 {
            PacketWriteEndInfo::EndPage
        } else {
            PacketWriteEndInfo::NormalPacket
        };
        let position = if last { total } else { ((i + 1) * FRAME) as u64 * TICKS_PER_SAMPLE };
        writer.write_packet(packet[..size].to_vec(), serial, end, position).ok()?;
    }
    Some(writer.into_inner().into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech_like(seconds: usize) -> Vec<i16> {
        (0..seconds * SAMPLE_RATE as usize)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                let voice = (t * 180.0 * std::f32::consts::TAU).sin() + 0.5 * (t * 900.0 * std::f32::consts::TAU).sin();
                (voice * (1.0 + (t * 3.0 * std::f32::consts::TAU).sin()) * 5000.0) as i16
            })
            .collect()
    }

    #[test]
    fn a_minute_is_a_tenth_of_the_size() {
        let samples = speech_like(60);
        let file = encode_ogg(&samples).unwrap();
        assert!(file.starts_with(b"OggS"));
        assert!(file.len() * 9 < samples.len() * 2, "{} bytes", file.len());
    }

    #[test]
    fn the_whole_recording_is_in_the_file() {
        for length in [1, 319, 320, 321, 16_000, 50_123] {
            let file = encode_ogg(&vec![1000; length]).unwrap();
            let mut reader = ogg::PacketReader::new(Cursor::new(file));
            let (mut packets, mut end, mut skip) = (0, 0, 0);
            while let Some(packet) = reader.read_packet().unwrap() {
                if packet.data.starts_with(b"OpusHead") {
                    skip = u16::from_le_bytes([packet.data[10], packet.data[11]]) as u64;
                }
                packets += 1;
                end = packet.absgp_page();
            }
            assert_eq!((end - skip) / TICKS_PER_SAMPLE, length as u64);
            assert!((packets - 2) * FRAME as u64 * TICKS_PER_SAMPLE >= end);
        }
        assert!(encode_ogg(&[]).is_some());
    }
}
