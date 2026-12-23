//! Makes the WAV files for the example songs.

use std::f64::consts::TAU;
use std::path::Path;

const RATE: u32 = 44_100;
/// One cycle with this length is a middle C at `RATE`.
const CYCLE: usize = 169;
/// 100 cycles of a middle C at `RATE`.
const SOLO_LOOP: usize = 16_856;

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
    write_big_beat(&directory, &noise)?;
    println!("{}", directory.display());
    Ok(())
}

/// Makes the samples for `examples/bigbeat.modc`.
fn write_big_beat(directory: &Path, noise: &[f64]) -> std::io::Result<()> {
    let hiss = |t: f64| noise[(t * f64::from(RATE)) as usize % noise.len()];

    let kick = render(0.32, |t| {
        let body = (TAU * (48.0 * t + 5.0 * (1.0 - (-t * 38.0).exp()))).sin();
        let click = hiss(t) * (-t * 400.0).exp();
        drive(2.5 * body * (-t * 9.0).exp() + 0.6 * click)
    });
    let snare = render(0.3, |t| {
        let body = (TAU * 185.0 * t).sin() + 0.6 * (TAU * 330.0 * t).sin();
        drive(1.6 * hiss(t) * (-t * 14.0).exp() + 1.4 * body * (-t * 26.0).exp())
    });
    let tom = render(0.4, |t| {
        let body = (TAU * (130.0 * t + 1.5 * (1.0 - (-t * 25.0).exp()))).sin();
        drive(1.8 * body * (-t * 9.0).exp())
    });
    let metal = |seconds: f64, decay: f64| {
        let sound = render(seconds, |t| hiss(t) * (-t * decay).exp());
        high_pass(&sound, 6500.0)
    };
    // A low E that opens and closes the filter on each note.
    let acid = saw(0.45, 82.41);
    let acid: Vec<f64> = low_pass(&acid, 6.0, |t| 180.0 + 2600.0 * (-t * 11.0).exp())
        .into_iter()
        .zip(fade(0.45, 0.05))
        .map(|(v, level)| 0.85 * drive(1.6 * v) * level)
        .collect();
    // An E minor seventh chord. The root is the E above middle C.
    let chord: Vec<f64> = [0.0, 3.0, 7.0, 10.0]
        .iter()
        .map(|semitones: &f64| saw(0.35, 329.63 * (semitones / 12.0).exp2()))
        .fold(vec![0.0; seconds(0.35)], |sum, voice| {
            sum.iter().zip(voice).map(|(a, b)| a + b * 0.3).collect()
        });
    let stab: Vec<f64> = low_pass(&chord, 1.5, |t| 500.0 + 5000.0 * (-t * 14.0).exp())
        .into_iter()
        .zip(fade(0.35, 0.1))
        .map(|(v, level)| 0.8 * drive(1.5 * v) * level)
        .collect();
    // Two saws make 100 and 101 cycles in `SOLO_LOOP` frames, so the loop has no click.
    let solo: Vec<f64> = (0..3 * SOLO_LOOP)
        .map(|frame| {
            let position = frame as f64 / SOLO_LOOP as f64;
            let wave = |cycles: f64| 1.0 - 2.0 * (position * cycles).fract();
            drive(2.2 * (wave(100.0) + wave(101.0)))
        })
        .collect();
    let solo: Vec<f64> = low_pass(&solo, 1.8, |_| 3200.0)
        .into_iter()
        .map(|v| 0.6 * v)
        .collect();
    let riser = render(3.75, hiss);
    let riser: Vec<f64> = low_pass(&riser, 5.0, |t| 200.0 * (t * 1.3).exp2().powf(1.15))
        .into_iter()
        .enumerate()
        .map(|(frame, v)| 0.35 * v * frame as f64 / seconds(3.75) as f64)
        .collect();

    for (name, frames) in [
        ("bb-kick", kick),
        ("bb-snare", snare),
        ("bb-tom", tom),
        ("bb-hat", metal(0.07, 55.0)),
        ("bb-open", metal(0.3, 11.0)),
        ("bb-crash", metal(2.0, 2.2)),
        ("bb-acid", acid),
        ("bb-stab", stab),
        ("bb-solo", solo),
        ("bb-riser", riser),
    ] {
        std::fs::write(directory.join(name).with_extension("wav"), wav(&frames))?;
    }
    Ok(())
}

fn render(seconds: f64, voice: impl Fn(f64) -> f64) -> Vec<f64> {
    (0..self::seconds(seconds))
        .map(|frame| voice(frame as f64 / f64::from(RATE)))
        .collect()
}

/// The number of frames in a period of time.
fn seconds(seconds: f64) -> usize {
    (seconds * f64::from(RATE)) as usize
}

/// Soft distortion. The result is always between -1 and 1.
fn drive(value: f64) -> f64 {
    value.tanh()
}

fn saw(seconds: f64, frequency: f64) -> Vec<f64> {
    render(seconds, |t| 1.0 - 2.0 * (t * frequency).fract())
}

/// Levels that are 1 and then decrease to 0 in the last `release` seconds.
fn fade(seconds: f64, release: f64) -> Vec<f64> {
    render(seconds, |t| ((seconds - t) / release).min(1.0))
}

/// A resonant state variable filter. `cutoff` gives the frequency at each time.
fn low_pass(input: &[f64], resonance: f64, cutoff: impl Fn(f64) -> f64) -> Vec<f64> {
    let (mut band, mut low) = (0.0, 0.0);
    input
        .iter()
        .enumerate()
        .map(|(frame, value)| {
            let frequency = cutoff(frame as f64 / f64::from(RATE)).min(18_000.0);
            let g = (TAU / 2.0 * frequency / f64::from(RATE)).tan();
            let k = 1.0 / resonance;
            let high = (value - low - (g + k) * band) / (1.0 + g * (g + k));
            let middle = g * high + band;
            band = g * high + middle;
            let out = g * middle + low;
            low = g * middle + out;
            out
        })
        .collect()
}

fn high_pass(input: &[f64], cutoff: f64) -> Vec<f64> {
    low_pass(input, 0.7, |_| cutoff)
        .iter()
        .zip(input)
        .map(|(low, value)| 0.7 * (value - low))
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
