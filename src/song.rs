//! The song model that the parser makes and the module writer reads.

use std::fmt;
use std::path::PathBuf;

use crate::effect::Effect;

/// The largest number of rows in an Impulse Tracker pattern.
pub const MAX_ROWS: usize = 200;
/// The smallest number of rows in an Impulse Tracker pattern.
pub const MIN_ROWS: usize = 32;

/// The largest number of channels in an Impulse Tracker module.
pub const MAX_CHANNELS: u8 = 64;

/// A note number. 0 is `C-0`, 60 is `C-5` (middle C) and 119 is `B-9`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Note(u8);

impl Note {
    pub const MIN: Note = Note(0);
    pub const C5: Note = Note(60);
    pub const MAX: Note = Note(119);

    /// Gives the note with a number from 0 to 119.
    pub fn new(number: u8) -> Option<Note> {
        (number <= Note::MAX.0).then_some(Note(number))
    }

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

    /// Gives the note that is `semitones` higher, or lower if the number is negative.
    pub fn transpose(self, semitones: i32) -> Option<Note> {
        let number = i32::from(self.0).checked_add(semitones)?;
        u8::try_from(number)
            .ok()
            .filter(|&number| number <= Note::MAX.0)
            .map(Note)
    }

    pub const fn number(self) -> u8 {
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

    /// Multiplies the level by `by / full`. The result is not more than 64. If `full` is 0, there
    /// is no proportion, and the level is a part of 64.
    pub fn scale(self, by: Level, full: Level) -> Level {
        let full = if full == Level::MIN { Level::MAX } else { full };
        let full = u32::from(full.0);
        let value = (u32::from(self.0) * u32::from(by.0) + full / 2) / full;
        u8::try_from(value)
            .ok()
            .and_then(Level::new)
            .unwrap_or(Level::MAX)
    }

    pub fn half(self) -> Level {
        Level(self.0 / 2)
    }

    pub fn value(self) -> u8 {
        self.0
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

/// The previous notes of a channel that are duplicates of a new note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duplicates {
    Note,
    Sample,
    Instrument,
}

/// The result for a duplicate when the channel plays a new note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicateAction {
    Cut,
    Release,
    Fade,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DuplicateCheck {
    pub duplicates: Duplicates,
    pub action: DuplicateAction,
}

/// The notes from `low` to `high`, and the sample that plays them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone {
    /// An index into `Song::samples`.
    pub sample: usize,
    pub low: Note,
    pub high: Note,
}

impl Instrument {
    pub fn has_envelope(&self) -> bool {
        self.volume_envelope.is_some() || self.pan_envelope.is_some() || self.tone.is_some()
    }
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
    pub duplicate_check: Option<DuplicateCheck>,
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
    /// The number of the channel, from 1 to [`MAX_CHANNELS`]. Tracks with the same number share the
    /// channel, and only one of them has a cell in a row. If there is no number, the writer selects
    /// a channel.
    pub channel: Option<u8>,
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

    #[test]
    fn transposes_only_to_notes_that_exist() {
        let transpose = |note, semitones| {
            Note::parse(note)
                .and_then(|note| note.transpose(semitones))
                .map(|note| note.to_string())
        };
        assert_eq!(transpose("A-4", 5).as_deref(), Some("D-5"));
        assert_eq!(transpose("C-1", -12).as_deref(), Some("C-0"));
        assert_eq!(transpose("C-0", -1), None);
        assert_eq!(transpose("B-9", 1), None);
        assert_eq!(transpose("C-5", i32::MAX), None);
    }

    #[test]
    fn scales_a_level() {
        let cases = [
            (40, 14, 40, 14),
            (20, 14, 40, 7),
            (64, 14, 10, 64),
            (9, 14, 0, 2),
            (1, 1, 64, 0),
        ];
        for (level, by, full, expected) in cases {
            let [level, by, full] = [level, by, full].map(|value| Level::new(value).unwrap());
            assert_eq!(level.scale(by, full).value(), expected);
        }
    }
}
