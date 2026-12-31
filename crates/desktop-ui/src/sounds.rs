//! Short sounds, made here from tones: no files, nobody else's work.

use domain::Sound;
use gpui_kit::{App, Global};
use std::f32::consts::TAU;

const RATE: u32 = 44_100;
/// Heard beside music, never above it.
const LOUDEST: f32 = 0.3;

/// Start in seconds, frequency and how fast it fades, per second.
type Note = (f32, f32, f32);
/// Multiples of the frequency and how strong they are.
type Color = &'static [(f32, f32)];

const SOFT: Color = &[(1., 1.), (2., 0.25), (3., 0.08)];
const METAL: Color = &[(1., 1.), (2.76, 0.45), (5.4, 0.2)];
const WOOD: Color = &[(1., 1.), (4., 0.3)];
const BRIGHT: Color = &[(1., 1.), (2., 0.6), (3., 0.4), (4., 0.2)];

fn notes(sound: Sound) -> (Color, &'static [Note]) {
    match sound {
        Sound::Off => (SOFT, &[]),
        Sound::Chime => (SOFT, &[(0., 659.3, 5.), (0.14, 784., 5.), (0.28, 1046.5, 4.)]),
        Sound::Bell => (METAL, &[(0., 880., 3.)]),
        Sound::Marimba => (WOOD, &[(0., 523.3, 11.), (0.11, 659.3, 11.), (0.22, 784., 11.), (0.33, 1046.5, 8.)]),
        Sound::Drop => (SOFT, &[(0., 1174.7, 22.), (0.07, 1568., 22.)]),
        Sound::Fanfare => (BRIGHT, &[(0., 523.3, 9.), (0.12, 523.3, 9.), (0.24, 523.3, 9.), (0.36, 784., 4.)]),
        Sound::Alert => (BRIGHT, &[(0., 440., 9.), (0.2, 349.2, 7.)]),
    }
}

/// One channel, from -1 to 1.
fn samples(sound: Sound) -> Vec<f32> {
    let (color, notes) = notes(sound);
    // Until a note is a hundredth of what it was.
    let end = notes.iter().map(|(start, _, fade)| start + 4.6 / fade).fold(0., f32::max);
    let count = (end * RATE as f32) as usize;
    let mut out = vec![0f32; count];
    for (start, frequency, fade) in notes {
        let first = (start * RATE as f32) as usize;
        for (index, sample) in out.iter_mut().skip(first).enumerate() {
            let at = index as f32 / RATE as f32;
            // Neither its start nor its end may click.
            let attack = (at / 0.004).min(1.);
            let tone: f32 = color
                .iter()
                .map(|(times, strength)| strength * (-at * fade * times.sqrt()).exp() * (TAU * frequency * times * at).sin())
                .sum();
            *sample += tone * attack;
        }
    }
    let peak = out.iter().fold(0f32, |peak, sample| peak.max(sample.abs())).max(f32::EPSILON);
    let ending = RATE as usize / 50;
    for (index, sample) in out.iter_mut().enumerate() {
        *sample *= LOUDEST / peak * ((count - index) as f32 / ending as f32).min(1.);
    }
    out
}

#[cfg(windows)]
fn sound_out(samples: Vec<f32>) -> Result<(), Box<dyn std::error::Error>> {
    use std::num::NonZero;
    let (one, rate) = (NonZero::<u16>::MIN, NonZero::new(RATE).ok_or("rate")?);
    let mut output = rodio::DeviceSinkBuilder::open_default_sink()?;
    output.log_on_drop(false);
    let player = rodio::Player::connect_new(output.mixer());
    player.append(rodio::buffer::SamplesBuffer::new(one, rate, samples));
    player.sleep_until_end();
    // What was handed over last is still on its way to the speakers.
    std::thread::sleep(std::time::Duration::from_millis(100));
    Ok(())
}

/// With what the system brings to play a file.
#[cfg(not(windows))]
fn sound_out(samples: Vec<f32>) -> Result<(), Box<dyn std::error::Error>> {
    use std::io::Write as _;
    use std::process::{Command, Stdio};
    let mut file = tempfile::Builder::new().prefix("gphotosunlimited-").suffix(".wav").tempfile()?;
    file.write_all(&wave(&samples))?;
    file.flush()?;
    let programs: &[&str] = if cfg!(target_os = "macos") { &["/usr/bin/afplay"] } else { &["pw-play", "paplay", "aplay"] };
    let quiet = |name: &&str| {
        let mut command = Command::new(name);
        command.arg(file.path()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command.status().is_ok_and(|status| status.success())
    };
    if programs.iter().any(quiet) { Ok(()) } else { Err("no program that plays sounds".into()) }
}

/// A WAV file of 16 bits.
#[cfg(any(not(windows), test))]
fn wave(samples: &[f32]) -> Vec<u8> {
    let size = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + size as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + size).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    // Plain samples, one channel.
    out.extend_from_slice(&[1, 0, 1, 0]);
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&[2, 0, 16, 0]);
    out.extend_from_slice(b"data");
    out.extend_from_slice(&size.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&((sample * f32::from(i16::MAX)) as i16).to_le_bytes());
    }
    out
}

/// Present where sounds may be heard. Tests are silent.
struct Speaker(std::sync::mpsc::SyncSender<Sound>);

impl Global for Speaker {}

pub fn install(cx: &mut App) {
    // One at a time; what comes meanwhile is left out.
    let (sender, wanted) = std::sync::mpsc::sync_channel(0);
    let work = move || {
        while let Ok(sound) = wanted.recv() {
            if let Err(error) = sound_out(samples(sound)) {
                tracing::warn!(%error, "no sound");
            }
        }
    };
    match std::thread::Builder::new().name("sounds".into()).spawn(work) {
        Ok(_) => cx.set_global(Speaker(sender)),
        Err(error) => tracing::warn!(%error, "no sounds"),
    }
}

pub fn play(sound: Sound, cx: &App) {
    if sound != Sound::Off
        && let Some(speaker) = cx.try_global::<Speaker>()
    {
        let _ = speaker.0.try_send(sound);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn every_sound_is_short_clean_and_its_own() {
        let mut heard: Vec<Vec<f32>> = Vec::new();
        for sound in Sound::ALL.into_iter().filter(|sound| *sound != Sound::Off) {
            let samples = samples(sound);
            let length = Duration::from_secs_f32(samples.len() as f32 / RATE as f32);
            assert!(length > Duration::from_millis(100) && length < Duration::from_secs(2), "{sound:?}: {length:?}");
            let peak = samples.iter().fold(0f32, |peak, sample| peak.max(sample.abs()));
            assert!(peak > 0.2 && peak <= LOUDEST + 0.001, "{sound:?}: {peak}");
            assert!(samples[0].abs() < 0.01 && samples.last().unwrap().abs() < 0.01, "{sound:?} clicks");
            assert!(!heard.contains(&samples), "{sound:?} is another one");
            let file = wave(&samples);
            assert_eq!(file.len(), 44 + samples.len() * 2);
            assert_eq!(u32::from_le_bytes(file[4..8].try_into().unwrap()) as usize, file.len() - 8);
            heard.push(samples);
        }
        assert!(samples(Sound::Off).is_empty());
    }

    /// By hand: `cargo test -p desktop-ui --lib -- --ignored heard`.
    #[test]
    #[ignore = "needs speakers"]
    fn all_are_heard() {
        for sound in Sound::ALL.into_iter().filter(|sound| *sound != Sound::Off) {
            sound_out(samples(sound)).unwrap();
        }
    }
}
