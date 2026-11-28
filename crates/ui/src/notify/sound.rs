use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cue {
    Finished,
    Input,
}

impl Cue {
    fn file(self) -> &'static str {
        match self {
            Cue::Finished => "finished.wav",
            Cue::Input => "input.wav",
        }
    }
}

#[cfg(target_os = "macos")]
const PLAYERS: &[&str] = &["/usr/bin/afplay"];

#[cfg(not(target_os = "macos"))]
const PLAYERS: &[&str] = &["/usr/bin/pw-play", "/usr/bin/paplay"];

pub(crate) fn play(cue: Cue, dir: Option<PathBuf>) {
    let Some(dir) = dir else { return };
    if cfg!(test) {
        return;
    }
    let Some(player) = PLAYERS.iter().copied().find(|p| Path::new(p).exists()) else {
        return;
    };
    let spawned = std::thread::Builder::new()
        .name("monochrome-cue".into())
        .spawn(move || {
            let Ok(path) = written(cue, &dir) else { return };
            let arg = path.display().to_string();
            if let Ok(waiter) = mono_core::process::spawn_detached(Path::new(player), &[arg]) {
                let _ = waiter.join();
            }
        });
    if let Err(e) = spawned {
        tracing::warn!("no sound: {:?}", e.kind());
    }
}

pub(crate) fn written(cue: Cue, dir: &Path) -> std::io::Result<PathBuf> {
    let dir = dir.join("sounds");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(cue.file());
    if !path.exists() {
        std::io::Write::write_all(&mut std::fs::File::create(&path)?, &wave(cue))?;
    }
    Ok(path)
}

type Layer = (f32, f32, f32, f32, f32, f32);
type Recipe = (f32, &'static [Layer], f32, f32, f32);

const RATE: usize = 48_000;

fn recipe(cue: Cue) -> Recipe {
    match cue {
        Cue::Finished => (
            0.5,
            &[
                (880., 880., 0., 0.004, 0.09, 0.06),
                (1108.73, 1108.73, 0.06, 0.004, 0.1, 0.06),
                (1318.51, 1318.51, 0.12, 0.004, 0.18, 0.07),
            ],
            0.1,
            0.22,
            0.16,
        ),
        Cue::Input => (
            0.44,
            &[
                (220., 440., 0., 0.04, 0.34, 0.055),
                (659.25, 659.25, 0.12, 0.045, 0.32, 0.04),
                (987.77, 987.77, 0.19, 0.045, 0.34, 0.032),
            ],
            0.16,
            0.28,
            0.18,
        ),
    }
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a two-second cue at a fixed rate"
)]
pub(crate) fn wave(cue: Cue) -> Vec<u8> {
    let (gain, layers, delay, feedback, wet) = recipe(cue);
    let rate = RATE as f32;
    let mut samples = vec![0f32; RATE * 2];
    for &(freq, end, offset, attack, decay, peak) in layers {
        let mut phase = 0.;
        for i in 0..((attack + decay) * rate) as usize {
            let t = i as f32 / rate;
            let envelope = if t < attack {
                0.0001 * (peak / 0.0001).powf(t / attack)
            } else {
                peak * (0.0001 / peak).powf((t - attack) / decay)
            };
            let hz = freq * (end / freq).powf((t / 0.32).min(1.));
            phase += std::f32::consts::TAU * hz / rate;
            let index = (offset * rate) as usize + i;
            if let Some(s) = samples.get_mut(index) {
                *s += phase.sin() * envelope;
            }
        }
    }
    let lag = ((delay * rate) as usize).max(1);
    let dry = samples.clone();
    for (i, sample) in samples.iter_mut().enumerate() {
        let mut distance = lag;
        let mut amplitude = wet;
        while distance <= i && amplitude > 0.0001 {
            *sample += dry[i - distance] * amplitude;
            amplitude *= feedback;
            distance += lag;
        }
        *sample *= gain * 0.55 * 4.;
    }
    let bytes = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX);
    let rate = u32::try_from(RATE).unwrap_or(u32::MAX);
    let mut wav = Vec::with_capacity(samples.len() * 2 + 44);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(bytes + 36).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&rate.to_le_bytes());
    wav.extend_from_slice(&(rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    for value in samples {
        wav.extend_from_slice(&((value.clamp(-1., 1.) * 32767.) as i16).to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cues_are_two_seconds_of_mono_pcm() {
        for cue in [Cue::Finished, Cue::Input] {
            let wav = wave(cue);
            assert_eq!(&wav[..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            assert_eq!(wav.len(), 192_044);
            assert!(wav[44..].iter().any(|v| *v != 0), "{cue:?} is not silent");
        }
        assert_ne!(wave(Cue::Finished), wave(Cue::Input));
    }

    #[test]
    fn a_cue_is_written_once_under_sounds() {
        let tmp = tempfile::tempdir().unwrap();
        let path = written(Cue::Input, tmp.path()).unwrap();
        assert_eq!(path, tmp.path().join("sounds").join("input.wav"));
        std::io::Write::write_all(&mut std::fs::File::create(&path).unwrap(), b"kept").unwrap();
        assert_eq!(written(Cue::Input, tmp.path()).unwrap(), path);
        let mut kept = Vec::new();
        std::io::Read::read_to_end(&mut std::fs::File::open(&path).unwrap(), &mut kept).unwrap();
        assert_eq!(kept, b"kept", "not rewritten");
        play(Cue::Input, Some(tmp.path().to_owned()));
    }
}
