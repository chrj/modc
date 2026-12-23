//! Makes the WAV files for `examples/winter.modc`.

use std::f64::consts::TAU;
use std::path::Path;

const RATE: u32 = 44_100;
/// One cycle with this length is a middle C at `RATE`.
const CYCLE: usize = 169;

fn main() -> std::io::Result<()> {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/samples");
    std::fs::create_dir_all(&directory)?;
    let noise = noise(RATE as usize);

    let kick = render(0.3, |t| {
        (TAU * (45.0 * t + 6.0 * (1.0 - (-t * 30.0).exp()))).sin() * (-t * 12.0).exp()
    });
    let snare = render(0.25, |t| {
        let hiss = noise[(t * f64::from(RATE)) as usize];
        (0.6 * hiss + 0.4 * (TAU * 190.0 * t).sin()) * (-t * 18.0).exp()
    });
    // The difference between adjacent values removes the low frequencies.
    let hat = render(0.08, |t| {
        let index = (t * f64::from(RATE)) as usize;
        0.5 * (noise[index + 1] - noise[index]) * (-t * 60.0).exp()
    });
    let bass = cycle(|phase| 0.7 * harmonics(phase, 8, |n| 1.0 / n));
    let lead = cycle(|phase| 0.7 * harmonics(phase, 15, |n| (n % 2.0) / n));
    let bell = render(1.5, |t| {
        let pitch = 261.63 * t;
        (TAU * pitch + 2.0 * (-t * 5.0).exp() * (TAU * pitch * 3.5).sin()).sin() * (-t * 3.0).exp()
    });

    for (name, frames) in [
        ("kick", kick),
        ("snare", snare),
        ("hat", hat),
        ("bass", bass),
        ("lead", lead),
        ("bell", bell),
    ] {
        std::fs::write(directory.join(name).with_extension("wav"), wav(&frames))?;
    }
    println!("{}", directory.display());
    Ok(())
}

fn render(seconds: f64, voice: impl Fn(f64) -> f64) -> Vec<f64> {
    let frames = (seconds * f64::from(RATE)) as usize;
    (0..frames)
        .map(|frame| voice(frame as f64 / f64::from(RATE)))
        .collect()
}

fn cycle(voice: impl Fn(f64) -> f64) -> Vec<f64> {
    (0..CYCLE)
        .map(|frame| voice(frame as f64 / CYCLE as f64))
        .collect()
}

fn harmonics(phase: f64, count: u32, level: impl Fn(f64) -> f64) -> f64 {
    (1..=count)
        .map(f64::from)
        .map(|n| level(n) * (TAU * n * phase).sin() * 0.6)
        .sum()
}

/// White noise from a linear congruential generator. The result is always the same.
fn noise(frames: usize) -> Vec<f64> {
    let mut state: u32 = 1;
    (0..frames)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(state) / f64::from(u32::MAX) * 2.0 - 1.0
        })
        .collect()
}

fn wav(frames: &[f64]) -> Vec<u8> {
    let size = frames.len() as u32 * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(RATE.to_le_bytes());
    out.extend((RATE * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(size.to_le_bytes());
    out.extend(
        frames
            .iter()
            .flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()),
    );
    out
}
