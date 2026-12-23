//! The song model that the parser makes and the module writer reads.

use std::fmt;
use std::path::PathBuf;

/// The largest number of rows in an Impulse Tracker pattern.
pub const MAX_ROWS: usize = 200;
/// The smallest number of rows in an Impulse Tracker pattern.
pub const MIN_ROWS: usize = 32;

/// A note number. 0 is `C-0`, 60 is `C-5` (middle C) and 119 is `B-9`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Note(u8);

impl Note {
    pub const MIN: Note = Note(0);
    pub const C5: Note = Note(60);
    pub const MAX: Note = Note(119);

    /// Parses tracker notation: `C-5` or `F#4`.
    pub fn parse(text: &str) -> Option<Note> {
        let &[letter, accidental, octave] = text.as_bytes() else {
            return None;
        };
        let semitone = match (letter, accidental) {
            (b'C', b'-') => 0,
            (b'C', b'#') => 1,
            (b'D', b'-') => 2,
            (b'D', b'#') => 3,
            (b'E', b'-') => 4,
            (b'F', b'-') => 5,
            (b'F', b'#') => 6,
            (b'G', b'-') => 7,
            (b'G', b'#') => 8,
            (b'A', b'-') => 9,
            (b'A', b'#') => 10,
            (b'B', b'-') => 11,
            _ => return None,
        };
        octave
            .is_ascii_digit()
            .then(|| Note((octave - b'0') * 12 + semitone))
    }

    pub fn number(self) -> u8 {
        self.0
    }
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const NAMES: [&str; 12] = [
            "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
        ];
        write!(f, "{}{}", NAMES[usize::from(self.0 % 12)], self.0 / 12)
    }
}

/// A level from 0 to 64. The volume and the pan position use this range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level(u8);

impl Level {
    pub const MIN: Level = Level(0);
    pub const MAX: Level = Level(64);

    pub fn new(value: u8) -> Option<Level> {
        (value <= 64).then_some(Level(value))
    }

    pub fn half(self) -> Level {
        Level(self.0 / 2)
    }

    pub fn value(self) -> u8 {
        self.0
    }
}

/// An Impulse Tracker effect: a letter from `A` to `Z` and a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Effect {
    /// 1 is `A` and 26 is `Z`.
    command: u8,
    parameter: u8,
}

impl Effect {
    /// Parses a letter and two hexadecimal digits: `A02`.
    pub fn parse(text: &str) -> Option<Effect> {
        let &[letter @ b'A'..=b'Z', high, low] = text.as_bytes() else {
            return None;
        };
        let high = char::from(high).to_digit(16)?;
        let low = char::from(low).to_digit(16)?;
        Some(Effect {
            command: letter - b'A' + 1,
            parameter: u8::try_from(high * 16 + low).ok()?,
        })
    }

    pub fn command(self) -> u8 {
        self.command
    }

    pub fn parameter(self) -> u8 {
        self.parameter
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Play(Note),
    Cut,
    /// Ends the sustain of the envelopes and starts the fade-out.
    Release,
}

/// One row of one track. The default cell is empty.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cell {
    pub event: Option<Event>,
    pub volume: Option<Level>,
    pub effect: Option<Effect>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loop {
    Off,
    All,
    /// `end` is the first frame after the loop.
    Range {
        start: u32,
        end: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub name: String,
    pub path: PathBuf,
    pub volume: Level,
    pub pan: Option<Level>,
    pub looping: Loop,
    /// The note that plays the file at its recorded speed.
    pub root: Note,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Point {
    pub tick: u16,
    pub value: i8,
}

/// The indexes of the first and the last point of a part of an envelope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub first: u8,
    pub last: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub points: Vec<Point>,
    pub looping: Option<Span>,
    /// The part that repeats until the note is released.
    pub sustain: Option<Span>,
}

/// The use of the third envelope. An IT instrument has one envelope for the pitch or the filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tone {
    Pitch(Envelope),
    Filter(Envelope),
}

/// The result for the previous note when the channel plays a new note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewNote {
    Cut,
    Continue,
    Release,
    Fade,
}

/// The notes from `low` to `high`, and the sample that plays them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone {
    /// An index into `Song::samples`.
    pub sample: usize,
    pub low: Note,
    pub high: Note,
}

impl Zone {
    /// A zone with all notes.
    pub fn full(sample: usize) -> Zone {
        Zone {
            sample,
            low: Note::MIN,
            high: Note::MAX,
        }
    }

    pub fn contains(self, note: Note) -> bool {
        (self.low..=self.high).contains(&note)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instrument {
    pub name: String,
    /// One zone or more. A note is not in more than one zone.
    pub zones: Vec<Zone>,
    /// Multiplies the volume of each note.
    pub volume: Level,
    pub volume_envelope: Option<Envelope>,
    pub pan_envelope: Option<Envelope>,
    pub tone: Option<Tone>,
    /// The speed of the fade-out. 0 is no fade-out.
    pub fade: u16,
    pub new_note: NewNote,
    /// The largest random change of the volume of a note, in percent.
    pub volume_swing: u8,
    /// The largest random change of the pan of a note, from 0 to 64.
    pub pan_swing: Level,
    pub cutoff: Option<u8>,
    pub resonance: Option<u8>,
}

/// The sound that a track plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// An index into `Song::samples`.
    Sample(usize),
    /// An index into `Song::instruments`.
    Instrument(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub source: Source,
    /// One cell for each row of the pattern.
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub name: String,
    pub rows: usize,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Song {
    pub title: String,
    pub tempo: u8,
    pub speed: u8,
    pub samples: Vec<Sample>,
    pub instruments: Vec<Instrument>,
    pub patterns: Vec<Pattern>,
    /// Indexes into `Song::patterns`, in play order.
    pub order: Vec<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_a_note_as_it_is_written() {
        for text in ["C-0", "C#5", "F-3", "A#2", "B-9"] {
            assert_eq!(Note::parse(text).unwrap().to_string(), text);
        }
    }
}
