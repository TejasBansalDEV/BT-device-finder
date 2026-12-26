//! The tracking beep and the loud "find me" chirp, generated in memory.

use std::sync::OnceLock;

const RATE: u32 = 44_100;
pub const CHIRP_SECONDS: f64 = 3.0;

/// Short soft tick for the parking-sensor beep.
pub fn beep() {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    play(WAV.get_or_init(|| wav(0.06, 0.35, |_| 1_200.0)));
}

/// Loud two-tone warble, easy to hear from another room.
pub fn chirp() {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    play(WAV.get_or_init(|| {
        wav(CHIRP_SECONDS, 0.95, |t| if ((t * 8.0) as u32).is_multiple_of(2) { 2_000.0 } else { 2_800.0 })
    }));
}

fn wav(seconds: f64, volume: f64, freq: impl Fn(f64) -> f64) -> Vec<u8> {
    let samples = (seconds * f64::from(RATE)) as u32;
    let data_len = samples * 2;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend(b"RIFF");
    out.extend((36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // mono
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());

    let mut phase = 0.0_f64;
    for i in 0..samples {
        let t = f64::from(i) / f64::from(RATE);
        phase += freq(t) / f64::from(RATE);
        // 5 ms fades stop the speaker from clicking.
        let fade = (t / 0.005).min((seconds - t) / 0.005).clamp(0.0, 1.0);
        let v = (phase * std::f64::consts::TAU).sin() * volume * fade;
        out.extend(((v * f64::from(i16::MAX)) as i16).to_le_bytes());
    }
    out
}

#[cfg(windows)]
fn play(wav: &'static [u8]) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    use windows::core::PCWSTR;
    // SAFETY: with SND_MEMORY the pointer is a WAV image, and it is 'static, so it
    // outlives the asynchronous playback.
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

#[cfg(not(windows))]
fn play(_wav: &'static [u8]) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_matches_its_data() {
        let w = wav(0.06, 0.5, |_| 1_000.0);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(w[4..8].try_into().unwrap()) as usize, w.len() - 8);
        assert_eq!(u32::from_le_bytes(w[40..44].try_into().unwrap()) as usize, w.len() - 44);
        assert!(w[44..].iter().any(|b| *b != 0));
    }
}
