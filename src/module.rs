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

/// A voice of the song. For a track without a channel number, this is its sound, and which of the
/// tracks with this sound it is in the pattern.
///
/// Each voice has the same channel in all patterns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    /// The channel with a number from the source text. Many sounds can use it.
    Numbered(u8),
    /// A channel for one sound.
    Automatic { source: Source, copy: usize },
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

/// Gives the voice of each channel. A voice without a number gets the first channel that is free in
/// all patterns.
///
/// A channel that no track uses can be in the list, before the last numbered channel.
pub fn assign_channels(patterns: &[Pattern]) -> Vec<Voice> {
    let mut numbers = Vec::new();
    let mut automatic = Vec::new();
    for voice in patterns.iter().flat_map(pattern_voices) {
        match voice {
            Voice::Numbered(number) => numbers.push(number),
            Voice::Automatic { .. } if !automatic.contains(&voice) => automatic.push(voice),
            Voice::Automatic { .. } => {}
        }
    }
    let last = numbers.iter().max().copied().unwrap_or(0);
    let mut automatic = automatic.into_iter();
    let mut voices: Vec<Voice> = (1..=last)
        .map(|number| {
            let is_free = !numbers.contains(&number);
            let voice = is_free.then(|| automatic.next()).flatten();
            voice.unwrap_or(Voice::Numbered(number))
        })
        .collect();
    voices.extend(automatic);
    voices
}

/// Finds the tracks with a channel number, which XM and MOD modules cannot have.
pub fn numbered_tracks(format: &str, song: &Song, places: &Places) -> Vec<Problem> {
    song.patterns
        .iter()
        .zip(&places.tracks)
        .flat_map(|(pattern, places)| pattern.tracks.iter().zip(places))
        .filter(|(track, _)| track.channel.is_some())
        .map(|(_, &at)| Problem {
            at,
            reason: format!("modc cannot write the track option `channel` to {format}. Remove it, or write an IT module"),
        })
        .collect()
}

/// The sounds of the song. The number of a sound in a pattern is its index here plus 1.
///
/// If the song has instruments, a pattern contains only the numbers of instruments. Thus a sample that a
/// track uses is also in this list.
pub fn number_sounds(song: &Song) -> Vec<Source> {
    if song.instruments.is_empty() {
        return (0..song.samples.len()).map(Source::Sample).collect();
    }
    let mut sounds: Vec<Source> = (0..song.instruments.len())
        .map(Source::Instrument)
        .collect();
    for track in song.patterns.iter().flat_map(|pattern| &pattern.tracks) {
        if !sounds.contains(&track.source) {
            sounds.push(track.source);
        }
    }
    sounds
}

pub fn pattern_voices(pattern: &Pattern) -> impl Iterator<Item = Voice> + '_ {
    pattern
        .tracks
        .iter()
        .enumerate()
        .map(|(index, track)| match track.channel {
            Some(number) => Voice::Numbered(number),
            None => Voice::Automatic {
                source: track.source,
                copy: pattern.tracks[..index]
                    .iter()
                    .filter(|earlier| earlier.source == track.source && earlier.channel.is_none())
                    .count(),
            },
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn gives_the_free_channels_to_tracks_without_a_number() {
        let tracks = "a: .*32\nb channel=2: .*32\na: .*32\na channel=2: .*32\nb channel=5: .*32";
        let source = format!(
            "song \"T\"\nsample a \"a\"\nsample b \"b\"\npattern p rows=32 {{\n{tracks}\n}}\npattern q rows=32 {{\na channel=3: .*32\na: .*32\n}}\norder p q"
        );
        let (song, _) = parse::parse(&source).unwrap();
        let automatic = |copy| Voice::Automatic {
            source: Source::Sample(0),
            copy,
        };
        assert_eq!(
            assign_channels(&song.patterns),
            [
                automatic(0),
                Voice::Numbered(2),
                Voice::Numbered(3),
                automatic(1),
                Voice::Numbered(5),
            ]
        );
        // The channels 1 to 3 have no track.
        let source =
            "song \"T\"\nsample a \"a\"\npattern p rows=32 {\na channel=4: .*32\n}\norder p";
        let (song, _) = parse::parse(source).unwrap();
        assert_eq!(
            assign_channels(&song.patterns),
            [1, 2, 3, 4].map(Voice::Numbered)
        );
    }
}
