//! Shift beep: a generated WAV played through `paplay` (same approach as the JS version).

use std::io;
use std::path::PathBuf;
use std::process::{Command, Stdio};

pub const FREQ_HZ: f64 = 3000.0;
pub const DURATION_SECS: f64 = 0.4;
pub const SAMPLE_RATE: u32 = 44_100;
const AMPLITUDE: f64 = 0.1;

/// 16-bit mono PCM WAV containing a sine tone.
pub fn generate_wav(freq: f64, duration: f64, sample_rate: u32) -> Vec<u8> {
    let num_samples = (f64::from(sample_rate) * duration).floor() as usize;
    let data_size = (num_samples * 2) as u32;

    let mut buf = Vec::with_capacity(44 + num_samples * 2);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(36 + data_size).to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_size.to_le_bytes());

    for i in 0..num_samples {
        let t = i as f64 / f64::from(sample_rate);
        let sample = (2.0 * std::f64::consts::PI * freq * t).sin() * AMPLITUDE * 32767.0;
        buf.extend_from_slice(&(sample.round() as i16).to_le_bytes());
    }
    buf
}

pub struct Beeper {
    wav_path: PathBuf,
}

impl Beeper {
    /// Writes the WAV file to the temp dir.
    pub fn new() -> io::Result<Self> {
        let wav_path = std::env::temp_dir().join("f1_g29_beep.wav");
        std::fs::write(&wav_path, generate_wav(FREQ_HZ, DURATION_SECS, SAMPLE_RATE))?;
        Ok(Self { wav_path })
    }

    /// Starts playback and returns immediately.
    pub fn play(&self) -> io::Result<()> {
        let mut child = Command::new("paplay")
            .arg(&self.wav_path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        // Reap the child so it doesn't linger as a zombie.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_has_a_valid_header_and_the_right_length() {
        let wav = generate_wav(FREQ_HZ, DURATION_SECS, SAMPLE_RATE);
        let samples = 17_640; // 44100 * 0.4
        assert_eq!(wav.len(), 44 + samples * 2);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 36 + samples as u32 * 2);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), samples as u32 * 2);
    }

    #[test]
    fn tone_is_quiet_but_not_silent() {
        let wav = generate_wav(FREQ_HZ, DURATION_SECS, SAMPLE_RATE);
        let peak = wav[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs())
            .max()
            .unwrap();
        // 10% of full scale, like the JS version.
        assert!((3000..=3300).contains(&peak), "peak was {peak}");
    }
}
