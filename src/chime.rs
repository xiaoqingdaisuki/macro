use std::{f32::consts::TAU, ptr::null_mut, sync::OnceLock};
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

const RATE: u32 = 24000;
const SAMPLES: u32 = RATE * 62 / 100;

fn bell(t: f32, hz: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    let phase = TAU * t * hz;
    let attack = (t / 0.012).min(1.0);
    let envelope = attack * attack * (3.0 - 2.0 * attack) * (-9.2 * t).exp();
    envelope * (phase.sin() + 0.115 * (phase * 2.003).sin() + 0.04 * (phase * 3.01).sin())
}

fn synthesize(on: bool) -> Vec<u8> {
    let bytes = SAMPLES * 2;
    let mut wav = Vec::with_capacity(44 + bytes as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]); // mono PCM
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(bytes.to_le_bytes());
    let (first, second) = if on {
        (523.25, 783.99)
    } else {
        (783.99, 523.25)
    };
    wav.resize(44 + bytes as usize, 0);
    for (i, out) in wav[44..].as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let i = i as u32;
        let t = i as f32 / RATE as f32;
        let fade = ((SAMPLES - 1 - i) as f32 / (RATE as f32 * 0.06)).min(1.0);
        let sample = bell(t, first) + 0.84 * bell(t - 0.145, second);
        *out = ((sample * fade * 5000.0) as i16).to_le_bytes();
    }
    wav
}

pub fn play(on: bool) -> bool {
    // Asynchronous playback requires the sample buffer to outlive the call.
    static TONES: [OnceLock<Vec<u8>>; 2] = [OnceLock::new(), OnceLock::new()];
    let wave = TONES[on as usize].get_or_init(|| synthesize(on));
    unsafe {
        PlaySoundW(
            wave.as_ptr().cast(),
            null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        ) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn two_distinct_quiet_tones_with_silent_edges() {
        let up = synthesize(true);
        let down = synthesize(false);
        assert_ne!(up, down);
        for wave in [up, down] {
            assert_eq!(wave.len(), 44 + 2 * SAMPLES as usize);
            let samples = wave[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(i16::from_le_bytes)
                .collect::<Vec<_>>();
            assert_eq!(samples[0], 0);
            assert_eq!(samples.last(), Some(&0));
            assert!((3000..8000).contains(&samples.iter().map(|s| s.abs()).max().unwrap()));
        }
    }
}
