//! The parts that the module writers have in common.

use std::fmt;

use crate::effect::Effect;
use crate::parse::{Places, Position};
use crate::song::{Instrument, Level, Loop, NewNote, Pattern, Sample, Song, Source, Tone};
use crate::wav::Audio;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooMany {
        format: &'static str,
        what: &'static str,
        count: usize,
        max: usize,
    },
    PatternTooLarge {
        pattern: String,
    },
    LoopTooLong {
        sample: String,
        end: u32,
        frames: usize,
    },
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooMany { format, what, count, max } => write!(
                f,
                "the song uses {count} {what}, but the {format} format has a limit of {max}"
            ),
            Error::PatternTooLarge { pattern } => write!(
                f,
                "the pattern `{pattern}` has too much data for the IT format. Divide it into two patterns"
            ),
            Error::LoopTooLong {
                sample,
                end,
                frames,
            } => write!(
                f,
                "the loop of the sample `{sample}` ends at {end}, but the file has {frames} frames"
            ),
            Error::TooLarge => write!(
                f,
                "the module is larger than 4 GiB. Use shorter samples"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// The reason that a writer does not make a module.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The parts of the song that the format cannot contain, in the order of the source text.
    Unsupported(Vec<Problem>),
    Module(Error),
}

impl From<Error> for Refusal {
    fn from(error: Error) -> Refusal {
        Refusal::Module(error)
    }
}

/// A part of the song that a format cannot contain, or an effect with a different sound.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    pub at: Position,
    pub reason: String,
}

/// Finds the effects that have a different sound in a format. The result has one item for each
/// difference, with the first position in the source text.
pub fn differences(
    format: &str,
    song: &Song,
    places: &Places,
    difference: impl Fn(Effect) -> Option<&'static str>,
) -> Vec<Problem> {
    let mut found: Vec<Problem> = Vec::new();
    for (pattern, places) in song.patterns.iter().zip(&places.cells) {
        for (track, places) in pattern.tracks.iter().zip(places) {
            for (cell, &at) in track.cells.iter().zip(places) {
                let Some(difference) = cell.effect.and_then(&difference) else {
                    continue;
                };
                let reason = format!(
                    "in {format}, {difference}. This is the first use. To find all uses, compile with `--strict`"
                );
                match found.iter_mut().find(|other| other.reason == reason) {
                    Some(other) => other.at = other.at.min(at),
                    None => found.push(Problem { at, reason }),
                }
            }
        }
    }
    found.sort();
    found
}

/// A voice of the song: a sound, and which of its tracks in a pattern this is.
///
/// Each voice has the same channel in all patterns.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Voice {
    pub source: Source,
    copy: usize,
}

pub fn check_limit(
    format: &'static str,
    what: &'static str,
    count: usize,
    max: usize,
) -> Result<(), Error> {
    if count > max {
        return Err(Error::TooMany {
            format,
            what,
            count,
            max,
        });
    }
    Ok(())
}

pub fn assign_channels(patterns: &[Pattern]) -> Vec<Voice> {
    let mut voices = Vec::new();
    for pattern in patterns {
        for voice in pattern_voices(pattern) {
            if !voices.contains(&voice) {
                voices.push(voice);
            }
        }
    }
    voices
}

/// The sounds of the song. The number of a sound in a pattern is its index here plus 1.
///
/// If the song has instruments, a pattern contains only the numbers of instruments. Thus a sample that a
/// track uses is also in this list.
pub fn number_sounds(song: &Song, voices: &[Voice]) -> Vec<Source> {
    if song.instruments.is_empty() {
        return (0..song.samples.len()).map(Source::Sample).collect();
    }
    let mut sounds: Vec<Source> = (0..song.instruments.len())
        .map(Source::Instrument)
        .collect();
    for voice in voices {
        if !sounds.contains(&voice.source) {
            sounds.push(voice.source);
        }
    }
    sounds
}

pub fn pattern_voices(pattern: &Pattern) -> impl Iterator<Item = Voice> + '_ {
    pattern
        .tracks
        .iter()
        .enumerate()
        .map(|(index, track)| Voice {
            source: track.source,
            copy: pattern.tracks[..index]
                .iter()
                .filter(|earlier| earlier.source == track.source)
                .count(),
        })
}

/// Finds the options of an instrument that XM and MOD do not have.
pub fn missing_options(format: &str, instrument: &Instrument) -> Vec<String> {
    [
        ("new-note", instrument.new_note != NewNote::Cut),
        ("duplicate", instrument.duplicate_check.is_some()),
        ("volume-swing", instrument.volume_swing > 0),
        ("pan-swing", instrument.pan_swing != Level::MIN),
        ("cutoff", instrument.cutoff.is_some()),
        ("resonance", instrument.resonance.is_some()),
        (
            "pitch-envelope",
            matches!(instrument.tone, Some(Tone::Pitch(_))),
        ),
        (
            "filter-envelope",
            matches!(instrument.tone, Some(Tone::Filter(_))),
        ),
    ]
    .into_iter()
    .filter(|(_, is_used)| *is_used)
    .map(|(option, _)| {
        format!("{format} has no equivalent for the option `{option}`. Remove it, or write an IT module")
    })
    .collect()
}

/// The first frame of the loop of a sample, and the first frame after the loop.
pub fn loop_range(sample: &Sample, audio: &Audio) -> Result<Option<(u32, u32)>, Error> {
    let frames = u32::try_from(audio.frames.len()).map_err(|_| Error::TooLarge)?;
    match sample.looping {
        Loop::Off => Ok(None),
        Loop::All => Ok(Some((0, frames))),
        Loop::Range { start, end } if end <= frames => Ok(Some((start, end))),
        Loop::Range { end, .. } => Err(Error::LoopTooLong {
            sample: sample.name.clone(),
            end,
            frames: audio.frames.len(),
        }),
    }
}

/// The playback rate for `C-5` that makes the root note play at the recorded speed.
pub fn c5_speed(sample: &Sample, rate: u32) -> u32 {
    let semitones = 60.0 - f64::from(sample.root.number());
    (f64::from(rate) * (semitones / 12.0).exp2()).round() as u32
}

/// Text with a fixed size that always ends with a zero byte.
pub fn text<const N: usize>(value: &str) -> [u8; N] {
    let mut out = [0; N];
    let ascii = value.chars().map(|c| match c {
        ' '..='~' => c as u8,
        _ => b'?',
    });
    for (slot, byte) in out[..N - 1].iter_mut().zip(ascii) {
        *slot = byte;
    }
    out
}
