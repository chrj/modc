//! A writer for Impulse Tracker (IT) modules.
//!
//! The module uses sample mode, 16-bit samples without compression, and linear slides.

use std::fmt;

use crate::song::{Cell, Event, Loop, Pattern, Sample, Song};
use crate::wav::Audio;

const MAX_CHANNELS: usize = 64;
const MAX_SAMPLES: usize = 99;
const MAX_PATTERNS: usize = 200;

const TRACKER_VERSION: u16 = 0x0214;
const FLAG_STEREO: u16 = 1;
const FLAG_LINEAR_SLIDES: u16 = 8;
const GLOBAL_VOLUME: u8 = 128;
const MIX_VOLUME: u8 = 48;
const PAN_CENTER: u8 = 32;
const CHANNEL_OFF: u8 = 128;
const ORDER_END: u8 = 255;

const SAMPLE_PRESENT: u8 = 1;
const SAMPLE_16_BIT: u8 = 2;
const SAMPLE_LOOP: u8 = 16;
const SAMPLE_SIGNED: u8 = 1;
const SAMPLE_PAN_ON: u8 = 128;

const NOTE_CUT: u8 = 254;
const MASK_NOTE: u8 = 1;
const MASK_SAMPLE: u8 = 2;
const MASK_VOLUME: u8 = 4;
const MASK_EFFECT: u8 = 8;
const MASK_FOLLOWS: u8 = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooMany {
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
            Error::TooMany { what, count, max } => write!(
                f,
                "the song uses {count} {what}, but the IT format has a limit of {max}"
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

/// A voice of the song: a sample, and which of its tracks in a pattern this is.
///
/// Each voice has the same channel in all patterns.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Voice {
    sample: usize,
    copy: usize,
}

/// Makes the bytes of an IT module. `audio` has one item for each sample of the song.
pub fn write(song: &Song, audio: &[Audio]) -> Result<Vec<u8>, Error> {
    let voices = assign_channels(&song.patterns);
    check_limit("channels", voices.len(), MAX_CHANNELS)?;
    check_limit("samples", song.samples.len(), MAX_SAMPLES)?;
    check_limit("patterns", song.patterns.len(), MAX_PATTERNS)?;

    let patterns = song
        .patterns
        .iter()
        .map(|pattern| pack_pattern(pattern, &voices))
        .collect::<Result<Vec<_>, _>>()?;

    let mut out = header(song, voices.len());
    out.extend(song.order.iter().map(|&index| index as u8));
    out.push(ORDER_END);

    let tables = out.len() + 4 * (song.samples.len() + patterns.len());
    let first_pattern = tables + SAMPLE_HEADER_SIZE * song.samples.len();
    let first_data = first_pattern + patterns.iter().map(Vec::len).sum::<usize>();

    for index in 0..song.samples.len() {
        out.extend(offset(tables + SAMPLE_HEADER_SIZE * index)?);
    }
    let mut position = first_pattern;
    for pattern in &patterns {
        out.extend(offset(position)?);
        position += pattern.len();
    }
    let mut position = first_data;
    for (sample, audio) in song.samples.iter().zip(audio) {
        out.extend(sample_header(sample, audio, position)?);
        position += audio.frames.len() * 2;
    }
    out.extend(patterns.into_iter().flatten());
    for audio in audio {
        out.extend(audio.frames.iter().flat_map(|frame| frame.to_le_bytes()));
    }
    Ok(out)
}

fn check_limit(what: &'static str, count: usize, max: usize) -> Result<(), Error> {
    if count > max {
        return Err(Error::TooMany { what, count, max });
    }
    Ok(())
}

fn offset(position: usize) -> Result<[u8; 4], Error> {
    u32::try_from(position)
        .map(u32::to_le_bytes)
        .map_err(|_| Error::TooLarge)
}

fn assign_channels(patterns: &[Pattern]) -> Vec<Voice> {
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

fn pattern_voices(pattern: &Pattern) -> impl Iterator<Item = Voice> + '_ {
    pattern
        .tracks
        .iter()
        .enumerate()
        .map(|(index, track)| Voice {
            sample: track.sample,
            copy: pattern.tracks[..index]
                .iter()
                .filter(|earlier| earlier.sample == track.sample)
                .count(),
        })
}

fn header(song: &Song, channels: usize) -> Vec<u8> {
    let mut out = b"IMPM".to_vec();
    out.extend(text::<26>(&song.title));
    // The row highlight: 4 rows for each beat, and 16 rows for each measure.
    out.extend([4, 16]);
    for count in [
        song.order.len() + 1,
        0,
        song.samples.len(),
        song.patterns.len(),
    ] {
        out.extend((count as u16).to_le_bytes());
    }
    for value in [
        TRACKER_VERSION,
        TRACKER_VERSION,
        FLAG_STEREO | FLAG_LINEAR_SLIDES,
        0,
    ] {
        out.extend(value.to_le_bytes());
    }
    out.extend([GLOBAL_VOLUME, MIX_VOLUME, song.speed, song.tempo, 128, 0]);
    // The song message (length and offset) and the reserved field.
    out.extend([0; 10]);
    out.extend((0..MAX_CHANNELS).map(|channel| {
        if channel < channels {
            PAN_CENTER
        } else {
            PAN_CENTER | CHANNEL_OFF
        }
    }));
    out.extend([64; MAX_CHANNELS]);
    out
}

const SAMPLE_HEADER_SIZE: usize = 80;

fn sample_header(sample: &Sample, audio: &Audio, position: usize) -> Result<Vec<u8>, Error> {
    let frames = u32::try_from(audio.frames.len()).map_err(|_| Error::TooLarge)?;
    let (loop_flag, start, end) = match sample.looping {
        Loop::Off => (0, 0, 0),
        Loop::All => (SAMPLE_LOOP, 0, frames),
        Loop::Range { start, end } if end <= frames => (SAMPLE_LOOP, start, end),
        Loop::Range { end, .. } => {
            return Err(Error::LoopTooLong {
                sample: sample.name.clone(),
                end,
                frames: audio.frames.len(),
            })
        }
    };

    let mut out = b"IMPS".to_vec();
    out.extend(text::<13>(&sample.name));
    out.push(64);
    out.push(SAMPLE_PRESENT | SAMPLE_16_BIT | loop_flag);
    out.push(sample.volume.value());
    out.extend(text::<26>(&sample.name));
    out.push(SAMPLE_SIGNED);
    out.push(
        sample
            .pan
            .map_or(PAN_CENTER, |pan| pan.value() | SAMPLE_PAN_ON),
    );
    for value in [frames, start, end, c5_speed(sample, audio.rate), 0, 0] {
        out.extend(value.to_le_bytes());
    }
    out.extend(offset(position)?);
    // The sample has no vibrato.
    out.extend([0; 4]);
    Ok(out)
}

/// The playback rate for `C-5` that makes the root note play at the recorded speed.
fn c5_speed(sample: &Sample, rate: u32) -> u32 {
    let semitones = 60.0 - f64::from(sample.root.number());
    (f64::from(rate) * (semitones / 12.0).exp2()).round() as u32
}

fn pack_pattern(pattern: &Pattern, voices: &[Voice]) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    for row in 0..pattern.rows {
        for (track, voice) in pattern.tracks.iter().zip(pattern_voices(pattern)) {
            let channel = voices.iter().position(|v| *v == voice);
            if let (Some(channel), Some(cell)) = (channel, track.cells.get(row)) {
                pack_cell(&mut data, channel, track.sample, cell);
            }
        }
        data.push(0);
    }
    let length = u16::try_from(data.len()).map_err(|_| Error::PatternTooLarge {
        pattern: pattern.name.clone(),
    })?;

    let mut out = length.to_le_bytes().to_vec();
    out.extend((pattern.rows as u16).to_le_bytes());
    out.extend([0; 4]);
    out.extend(data);
    Ok(out)
}

fn pack_cell(out: &mut Vec<u8>, channel: usize, sample: usize, cell: &Cell) {
    let mut mask = 0;
    let mut data = Vec::new();
    match cell.event {
        Some(Event::Play(note)) => {
            mask |= MASK_NOTE | MASK_SAMPLE;
            data.extend([note.number(), sample as u8 + 1]);
        }
        Some(Event::Cut) => {
            mask |= MASK_NOTE;
            data.push(NOTE_CUT);
        }
        None => {}
    }
    if let Some(volume) = cell.volume {
        mask |= MASK_VOLUME;
        data.push(volume.value());
    }
    if let Some(effect) = cell.effect {
        mask |= MASK_EFFECT;
        data.extend([effect.command(), effect.parameter()]);
    }
    if mask == 0 {
        return;
    }
    out.extend([(channel as u8 + 1) | MASK_FOLLOWS, mask]);
    out.extend(data);
}

/// Text with a fixed size that always ends with a zero byte.
fn text<const N: usize>(value: &str) -> [u8; N] {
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
    use crate::parse::parse;

    fn audio(rate: u32, frames: usize) -> Audio {
        Audio {
            rate,
            frames: vec![258; frames],
        }
    }

    fn u32_at(bytes: &[u8], offset: usize) -> usize {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn writes_each_part_at_its_offset() {
        let song = parse(concat!(
            "song \"Tiny\" tempo=140 speed=3\n",
            "sample a \"a.wav\" volume=40 pan=10 root=C-4 loop=2..4\n",
            "pattern p rows=32 {\n",
            "a: C-5:32/A02 ^^ .*30\n",
            "a: . D-5 .*30\n",
            "}\n",
            "order p*2\n",
        ))
        .unwrap();
        let bytes = write(&song, &[audio(8000, 4)]).unwrap();

        assert_eq!(&bytes[..9], b"IMPMTiny\0");
        assert_eq!(&bytes[32..40], [3, 0, 0, 0, 1, 0, 1, 0]);
        assert_eq!(&bytes[50..52], [3, 140]);
        assert_eq!(&bytes[64..67], [32, 32, 160]);
        assert_eq!(&bytes[192..195], [0, 0, 255]);

        let sample = &bytes[u32_at(&bytes, 195)..];
        assert_eq!(&sample[..6], b"IMPSa\0");
        assert_eq!(&sample[17..20], [64, 19, 40]);
        assert_eq!(&sample[46..48], [1, 138]);
        assert_eq!(
            [48, 52, 56, 60].map(|at| u32_at(sample, at)),
            [4, 2, 4, 16000]
        );
        assert_eq!(&bytes[u32_at(sample, 72)..], [2, 1, 2, 1, 2, 1, 2, 1]);

        let pattern = &bytes[u32_at(&bytes, 199)..];
        assert_eq!(&pattern[..8], [46, 0, 32, 0, 0, 0, 0, 0]);
        assert_eq!(
            &pattern[8..24],
            [129, 15, 60, 1, 32, 1, 2, 0, 129, 1, 254, 130, 3, 62, 1, 0]
        );
    }

    #[test]
    fn keeps_a_voice_on_one_channel() {
        let song = parse(concat!(
            "song \"T\"\nsample a \"a\"\nsample b \"b\"\n",
            "pattern p rows=32 {\na: x .*31\nb: x .*31\n}\n",
            "pattern q rows=32 {\nb: x .*31\na: x .*31\na: x .*31\n}\n",
            "order p q\n",
        ))
        .unwrap();
        let voices = assign_channels(&song.patterns);
        let packed = pack_pattern(&song.patterns[1], &voices).unwrap();
        assert_eq!(
            &packed[8..21],
            [130, 3, 60, 2, 129, 3, 60, 1, 131, 3, 60, 1, 0]
        );
    }

    #[test]
    fn reports_format_limits() {
        let tracks = "a: x .*31\n".repeat(65);
        let song = |options: &str, tracks: &str| {
            parse(&format!(
                "song \"T\"\nsample a \"a\" {options}\npattern p rows=32 {{\n{tracks}}}\norder p"
            ))
            .unwrap()
        };
        assert_eq!(
            write(&song("", &tracks), &[audio(8000, 4)]),
            Err(Error::TooMany {
                what: "channels",
                count: 65,
                max: 64
            })
        );
        assert_eq!(
            write(&song("loop=0..5", ""), &[audio(8000, 4)]),
            Err(Error::LoopTooLong {
                sample: "a".to_string(),
                end: 5,
                frames: 4
            })
        );
    }
}
