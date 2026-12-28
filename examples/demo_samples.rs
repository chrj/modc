//! Makes the WAV files for the example songs.

use std::f64::consts::TAU;
use std::path::Path;

const RATE: u32 = 44_100;
/// One cycle with this length is a middle C at `RATE`.
const CYCLE: usize = 169;
/// 100 cycles of a middle C at `RATE`.
const SOLO_LOOP: usize = 16_856;
/// The sample rate for `examples/four-channels.modc`. One cycle of 64 frames is a middle C.
///
/// A MOD module cannot play a sample at more than approximately 31 kHz.
/// With this rate, a sample can play almost an octave above its recorded pitch.
const SMALL_RATE: u32 = 16_744;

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

    write_small(&directory, &kick, &snare, &hat)?;
    for (name, frames) in [
        ("kick", kick),
        ("snare", snare),
        ("hat", hat),
        ("bass", bass),
        ("lead", lead),
        ("bell", bell),
    ] {
        std::fs::write(
            directory.join(name).with_extension("wav"),
            wav(&frames, RATE),
        )?;
    }
    write_big_beat(&directory, &noise)?;
    write_cowbells(&directory, &noise)?;
    write_percussion(&directory, &noise)?;
    write_keys(&directory, &noise)?;
    write_transitions(&directory, &noise)?;
    write_chips(&directory)?;
    println!("{}", directory.display());
    Ok(())
}

/// Makes the chord, the lead and the riser for `examples/bigbeat.modc`
/// and `examples/citrus-alarm.modc`.
///
/// `examples/instrument-demo.modc` also uses the lead.
fn write_big_beat(directory: &Path, noise: &[f64]) -> std::io::Result<()> {
    let hiss = |t: f64| noise[(t * f64::from(RATE)) as usize % noise.len()];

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

    for (name, frames) in [("bb-stab", stab), ("bb-solo", solo), ("bb-riser", riser)] {
        std::fs::write(
            directory.join(name).with_extension("wav"),
            wav(&frames, RATE),
        )?;
    }
    Ok(())
}

/// Makes the drums and the waves for `examples/four-channels.modc`.
fn write_small(directory: &Path, kick: &[f64], snare: &[f64], hat: &[f64]) -> std::io::Result<()> {
    let wave = |frames: usize, count: u32, level: fn(f64) -> f64| -> Vec<f64> {
        (0..frames)
            .map(|frame| harmonics(frame as f64 / frames as f64, count, level))
            .collect()
    };
    // The bass has two times the frames, so its pitch is an octave lower.
    // For the low notes of the song, the harmonics 5 to 8 are between 250 Hz and 400 Hz.
    // They are quieter, so the snare is easier to hear.
    let bass = wave(128, 12, |n| {
        if (5.0..=8.0).contains(&n) {
            0.35 / n
        } else {
            1.0 / n
        }
    });
    let lead = wave(64, 15, |n| (n % 2.0) / n);
    for (name, frames) in [
        ("small-kick", reduce(kick)),
        ("small-snare", reduce(snare)),
        ("small-hat", reduce(hat)),
        ("small-bass", bass),
        ("small-lead", lead),
    ] {
        std::fs::write(
            directory.join(name).with_extension("wav"),
            wav(&scale(&frames, 0.8), SMALL_RATE),
        )?;
    }
    Ok(())
}

/// Changes the sample rate from `RATE` to `SMALL_RATE`.
fn reduce(input: &[f64]) -> Vec<f64> {
    let input = low_pass(input, 0.7, |_| 7000.0);
    let step = f64::from(RATE) / f64::from(SMALL_RATE);
    (0..)
        .map(|frame| f64::from(frame) * step)
        .map_while(|position| {
            let index = position as usize;
            let part = position.fract();
            Some(input.get(index)? * (1.0 - part) + input.get(index + 1)? * part)
        })
        .collect()
}

/// The C above middle C. The cowbells have this pitch.
const HIGH_C: f64 = 523.25;

/// Makes an electronic cowbell, and a cowbell for a hand and a stick.
fn write_cowbells(directory: &Path, noise: &[f64]) -> std::io::Result<()> {
    // Two square waves that are almost a fifth apart.
    let square = |t: f64, frequency: f64| {
        (1..=15)
            .step_by(2)
            .map(f64::from)
            .map(|n| (TAU * n * frequency * t).sin() / n)
            .sum::<f64>()
    };
    let electronic = render(0.6, |t| {
        let level = 0.5 * (-t * 45.0).exp() + 0.5 * (-t * 7.0).exp();
        (square(t, HIGH_C) + 0.7 * square(t, HIGH_C * 1.49)) * level
    });
    let electronic = high_pass(&electronic, 400.0);
    std::fs::write(
        directory.join("small-cowbell.wav"),
        wav(&reduce(&scale(&electronic, 0.8)), SMALL_RATE),
    )?;
    // The parts of the sound of a metal plate, and the hit of the stick.
    let metal = [
        (1.0, 1.0, 14.0),
        (1.51, 0.8, 18.0),
        (2.74, 0.5, 30.0),
        (4.3, 0.3, 45.0),
    ];
    let hand = render(0.4, |t| {
        let plate: f64 = metal
            .iter()
            .map(|(ratio, level, decay)| {
                level * (TAU * HIGH_C * ratio * t).sin() * (-t * decay).exp()
            })
            .sum();
        0.4 * drive(2.0 * plate) + 0.3 * hiss(noise, t) * (-t * 250.0).exp()
    });
    write_all(
        directory,
        [
            ("cowbell", scale(&electronic, 0.8)),
            ("cowbell-hand", scale(&hand, 0.8)),
        ],
    )
}

fn write_percussion(directory: &Path, noise: &[f64]) -> std::io::Result<()> {
    // The drum starts at a higher pitch, and `bend` is the size of this change in cycles.
    let skin = |t: f64, frequency: f64, bend: f64, decay: f64| {
        (TAU * (frequency * t + bend * (1.0 - (-t * 40.0).exp()))).sin() * (-t * decay).exp()
    };
    let conga = render(0.4, |t| {
        skin(t, 196.0, 0.6, 11.0)
            + 0.3 * skin(t, 312.0, 0.3, 25.0)
            + 0.2 * hiss(noise, t) * (-t * 200.0).exp()
    });
    let slap = render(0.15, |t| {
        0.6 * skin(t, 330.0, 0.4, 40.0) + 0.6 * hiss(noise, t) * (-t * 60.0).exp()
    });
    let clave = render(0.12, |t| (TAU * 2500.0 * t).sin() * (-t * 45.0).exp());
    let rim = render(0.1, |t| {
        ((TAU * 1700.0 * t).sin() + 0.6 * (TAU * 450.0 * t).sin()) * (-t * 60.0).exp()
    });
    let shaker = render(0.12, |t| {
        hiss(noise, t) * (t * 40.0).min(1.0) * (-t * 35.0).exp()
    });
    // A clap is four short bursts of noise.
    let clap = render(0.3, |t| {
        let burst = (0..3)
            .map(|n| t - f64::from(n) * 0.011)
            .filter(|time| *time >= 0.0)
            .map(|time| (-time * 250.0).exp())
            .fold(0.0, f64::max);
        let tail = if t > 0.033 {
            (-(t - 0.033) * 22.0).exp()
        } else {
            0.0
        };
        hiss(noise, t) * burst.max(tail)
    });
    let clap = low_pass(&high_pass(&clap, 700.0), 1.2, |_| 3500.0);
    let open_hat = render(0.35, |t| hiss(noise, t) * (-t * 11.0).exp());
    let club_kick = render(0.4, |t| {
        drive(2.5 * skin(t, 48.0, 3.0, 9.0)) + 0.2 * hiss(noise, t) * (-t * 300.0).exp()
    });
    // The pitch falls from a higher start, and the distortion adds harmonics for small speakers.
    let hard_kick = render(0.35, |t| {
        let body = skin(t, 55.0, 4.5, 11.0) + 0.35 * skin(t, 110.0, 4.0, 18.0);
        drive(4.0 * body) + 0.5 * hiss(noise, t) * (-t * 350.0).exp()
    });
    // A short click, and then two tones and noise that decrease quickly.
    let tight_snare = render(0.22, |t| {
        let click = 0.9 * hiss(noise, t) * (-t * 400.0).exp();
        let body = 0.6 * skin(t, 185.0, 1.0, 26.0) + 0.3 * skin(t, 330.0, 0.5, 34.0);
        drive(1.6 * (click + body + 0.55 * hiss(noise, t) * (-t * 20.0).exp()))
    });
    // The low tone of this kick is 65 Hz.
    let round_kick = render(0.3, |t| {
        drive(2.2 * skin(t, 65.0, 3.0, 10.0)) + 0.25 * hiss(noise, t) * (-t * 350.0).exp()
    });
    let boom = render(1.4, |t| {
        // The pitch is C, three octaves below middle C.
        let phase = 65.41 * t + 0.8 * (1.0 - (-t * 30.0).exp());
        drive(3.0 * ((TAU * phase).sin() + 0.35 * (TAU * 2.0 * phase).sin()) * (-t * 1.8).exp())
            * ((1.4 - t) * 20.0).min(1.0)
    });
    write_all(
        directory,
        [
            ("conga", scale(&conga, 0.8)),
            ("conga-slap", scale(&slap, 0.8)),
            ("clave", scale(&clave, 0.7)),
            ("rim", scale(&room(&rim), 0.7)),
            ("shaker", scale(&high_pass(&shaker, 5000.0), 0.6)),
            ("clap", scale(&room(&clap), 0.8)),
            ("open-hat", scale(&high_pass(&open_hat, 7000.0), 0.6)),
            ("club-kick", scale(&club_kick, 0.95)),
            ("round-kick", scale(&round_kick, 0.95)),
            ("tight-snare", scale(&tight_snare, 0.85)),
            ("hard-kick", scale(&hard_kick, 0.98)),
            ("boom", scale(&boom, 0.9)),
        ],
    )
}

fn write_keys(directory: &Path, noise: &[f64]) -> std::io::Result<()> {
    const MIDDLE_C: f64 = 261.63;
    // The high harmonics of a string end first.
    let string = |t: f64, frequency: f64, decay: f64| {
        (1..=12)
            .map(f64::from)
            .map(|n| {
                let stretch = n * (1.0 + 0.0004 * n * n).sqrt();
                (TAU * frequency * stretch * t).sin() * (-t * decay * (0.5 + 0.5 * n)).exp() / n
            })
            .sum::<f64>()
    };
    let piano = render(1.6, |t| {
        (string(t, MIDDLE_C, 2.4) + 0.6 * string(t, MIDDLE_C * 1.002, 2.8))
            * ((1.6 - t) * 20.0).min(1.0)
            + 0.15 * hiss(noise, t) * (-t * 150.0).exp()
    });
    // One sine wave changes the phase of the other, and the sound becomes softer.
    let electric = render(1.6, |t| {
        let phase = TAU * MIDDLE_C * t;
        let hammer = 0.25 * (-t * 30.0).exp() * (phase * 14.0).sin();
        (phase + 1.4 * (-t * 4.0).exp() * phase.sin() + hammer).sin()
            * (-t * 2.2).exp()
            * ((1.6 - t) * 20.0).min(1.0)
    });
    let upright = render(1.0, |t| {
        (string(t, MIDDLE_C / 4.0, 3.0) + 0.1 * hiss(noise, t) * (-t * 120.0).exp())
            * ((1.0 - t) * 20.0).min(1.0)
    });
    let organ = cycle(|phase| {
        [
            (1.0, 1.0),
            (2.0, 0.8),
            (3.0, 0.6),
            (4.0, 0.3),
            (6.0, 0.2),
            (8.0, 0.2),
        ]
        .iter()
        .map(|(n, level)| level * (TAU * n * phase).sin())
        .sum()
    });
    let reed_wave = |phase| {
        harmonics(
            phase,
            20,
            |n| if n % 2.0 == 1.0 { 1.0 } else { 0.5 } / n.powf(0.8),
        )
    };
    let reed = cycle(reed_wave);
    // 201 cycles in the time of 200. With `reed`, it makes a wide sound.
    let reed_wide: Vec<f64> = (0..2 * SOLO_LOOP)
        .map(|frame| reed_wave(frame as f64 / (2 * SOLO_LOOP) as f64 * 201.0))
        .collect();
    let flute = cycle(|phase| harmonics(phase, 4, |n| [1.0, 0.35, 0.12, 0.04][n as usize - 1]));
    let sub = cycle(|phase| harmonics(phase, 4, |n| [1.0, 0.45, 0.2, 0.08][n as usize - 1]));
    // The waves make 99, 100 and 101 cycles in the loop, so the loop has no click.
    let strings: Vec<f64> = (0..2 * SOLO_LOOP)
        .map(|frame| {
            let position = frame as f64 / SOLO_LOOP as f64;
            [99.0, 100.0, 101.0]
                .iter()
                .map(|cycles| 1.0 - 2.0 * (position * cycles).fract())
                .sum()
        })
        .collect();
    let strings = low_pass(&strings, 0.7, |_| 3500.0);
    write_all(
        directory,
        [
            ("piano", scale(&piano, 0.8)),
            ("electric", scale(&electric, 0.8)),
            ("upright", scale(&upright, 0.9)),
            ("organ", scale(&organ, 0.7)),
            ("reed", scale(&reed, 0.7)),
            ("reed-wide", scale(&reed_wide, 0.7)),
            ("flute", scale(&flute, 0.7)),
            ("sub", scale(&sub, 0.8)),
            ("strings", scale(&strings, 0.7)),
        ],
    )
}

/// Makes the pulse waves for `examples/chiptune.modc`, as in a home computer from the eighties.
fn write_chips(directory: &Path) -> std::io::Result<()> {
    // `width` is the part of a cycle in which the pulse is high.
    let pulse = |phase: f64, width: f64| -> f64 {
        (1..=20)
            .map(f64::from)
            .map(|n| (TAU / 2.0 * n * width).sin() * (TAU * n * (phase - width / 2.0)).cos() / n)
            .sum()
    };
    // The width changes slowly. It makes one full movement in the loop, so the loop has no click.
    let sweep: Vec<f64> = (0..SOLO_LOOP)
        .map(|frame| {
            let position = frame as f64 / SOLO_LOOP as f64;
            pulse(position * 100.0, 0.3 + 0.18 * (TAU * position).sin())
        })
        .collect();
    write_all(
        directory,
        [
            ("pulse-sweep", scale(&sweep, 0.7)),
            ("pulse-half", scale(&cycle(|phase| pulse(phase, 0.5)), 0.7)),
            ("pulse-thin", scale(&cycle(|phase| pulse(phase, 0.2)), 0.7)),
        ],
    )
}

/// Makes the sounds between two parts of a song, and the noise of a record.
fn write_transitions(directory: &Path, noise: &[f64]) -> std::io::Result<()> {
    const SWELL: f64 = 1.5;
    let cymbal = |t: f64, decay: f64| {
        let ring: f64 = [3217.0, 4129.0, 5381.0, 6733.0, 8467.0]
            .iter()
            .map(|frequency| (TAU * frequency * t).sin())
            .sum();
        (hiss(noise, t) + 0.12 * ring) * (-t * decay).exp()
    };
    let crash = render(1.8, |t| cymbal(t, 2.6) * ((1.8 - t) * 5.0).min(1.0));
    // A cymbal that plays backward.
    let swell = render(SWELL, |t| cymbal(SWELL - t, 3.0) * (t * 5.0).min(1.0));
    // A small part of the noise values makes a click. The other values are quiet.
    let clicks: Vec<f64> = noise
        .iter()
        .map(|v| {
            if v.abs() > 0.9997 {
                v.signum()
            } else {
                0.012 * v
            }
        })
        .collect();
    let crackle = low_pass(&clicks, 0.8, |_| 5000.0);
    write_all(
        directory,
        [
            ("crash", scale(&high_pass(&crash, 3000.0), 0.6)),
            ("swell", scale(&high_pass(&swell, 2500.0), 0.6)),
            ("crackle", scale(&crackle, 0.5)),
        ],
    )
}

/// Adds the echoes of a small room.
fn room(frames: &[f64]) -> Vec<f64> {
    let tail = seconds(0.3);
    let mut out = frames.to_vec();
    out.resize(frames.len() + tail, 0.0);
    // The delays have no common factor, so the echoes do not make a tone.
    for (delay, level) in [(1117, 0.35), (1361, 0.3), (1777, 0.25), (2393, 0.2)] {
        for frame in delay..out.len() {
            out[frame] += level * 0.5 * out[frame - delay];
        }
    }
    let length = out.len();
    out.iter()
        .enumerate()
        .map(|(frame, v)| v * ((length - frame) as f64 / tail as f64).min(1.0))
        .collect()
}

fn write_all<const N: usize>(
    directory: &Path,
    samples: [(&str, Vec<f64>); N],
) -> std::io::Result<()> {
    for (name, frames) in samples {
        std::fs::write(
            directory.join(name).with_extension("wav"),
            wav(&frames, RATE),
        )?;
    }
    Ok(())
}

/// Changes the volume, so that the loudest frame has the level `peak`.
fn scale(frames: &[f64], peak: f64) -> Vec<f64> {
    let loudest = frames.iter().fold(0.0, |max: f64, v| max.max(v.abs()));
    frames.iter().map(|v| v / loudest * peak).collect()
}

/// The value of the noise at a time.
fn hiss(noise: &[f64], t: f64) -> f64 {
    noise[(t * f64::from(RATE)) as usize % noise.len()]
}

fn high_pass(input: &[f64], cutoff: f64) -> Vec<f64> {
    let low = low_pass(input, 0.7, |_| cutoff);
    input.iter().zip(low).map(|(v, low)| v - low).collect()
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

fn wav(frames: &[f64], rate: u32) -> Vec<u8> {
    let size = frames.len() as u32 * 2;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(size.to_le_bytes());
    out.extend(
        frames
            .iter()
            .flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()),
    );
    out
}
