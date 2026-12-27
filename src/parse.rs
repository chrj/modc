//! The parser from source text to a [`Song`].

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use crate::chord::Chord;
use crate::effect::Effect;
use crate::song::{
    Cell, DuplicateAction, DuplicateCheck, Duplicates, Envelope, Event, Instrument, Level, Loop,
    NewNote, Note, Pattern, Point, Sample, Song, Source, Span, Tone, Track, Zone, MAX_CHANNELS,
    MAX_ROWS, MIN_ROWS,
};

const DEFAULT_ROWS: usize = 64;
pub const DEFAULT_TEMPO: u8 = 125;
pub const DEFAULT_SPEED: u8 = 6;
pub const MAX_ORDER: usize = 255;
/// The fastest fade-out. A released note is silent after 4 ticks.
pub const DEFAULT_FADE: u16 = 256;
const INSTRUMENT_USAGE: &str = "write `instrument name sample`, with the name of a sample";
const COLON_USAGE: &str =
    "write a colon after the last option of the track: `lead chords=channels: C-5maj`";
/// The words that start a declaration.
const KEYWORDS: [&str; 6] = ["song", "sample", "instrument", "phrase", "pattern", "order"];
pub const MAX_POINTS: usize = 25;
const MAX_TICK: u16 = 9999;

/// A syntax error. The line and the column start at 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub column: usize,
    pub reason: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.reason)
    }
}

impl std::error::Error for Error {}

/// All the syntax errors of a song, in the order of the source text. There is one or more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Errors {
    pub first: Error,
    pub others: Vec<Error>,
}

impl From<Error> for Errors {
    fn from(first: Error) -> Errors {
        Errors {
            first,
            others: Vec::new(),
        }
    }
}

/// A position in the source text. The line and the column start at 1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: usize,
    pub column: usize,
}

impl Position {
    fn error(self, reason: impl Into<String>) -> Error {
        Error {
            line: self.line,
            column: self.column,
            reason: reason.into(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Word<'a> {
    text: &'a str,
    at: Position,
}

impl<'a> Word<'a> {
    fn error(self, reason: impl Into<String>) -> Error {
        self.at.error(reason)
    }

    fn quoted(self) -> Result<&'a str, Error> {
        self.text
            .strip_prefix('"')
            .and_then(|rest| rest.strip_suffix('"'))
            .ok_or_else(|| self.error(format!("expected text in quotes, found `{}`", self.text)))
    }

    fn option(self) -> Result<(&'a str, &'a str), Error> {
        self.text
            .split_once('=')
            .ok_or_else(|| self.error(format!("expected `name=value`, found `{}`", self.text)))
    }

    fn number<T: FromStr + PartialOrd + fmt::Display>(
        self,
        text: &str,
        min: T,
        max: T,
    ) -> Result<T, Error> {
        text.parse()
            .ok()
            .filter(|value| (&min..=&max).contains(&value))
            .ok_or_else(|| {
                self.error(format!(
                    "`{text}` is not a whole number from {min} to {max}"
                ))
            })
    }

    fn level(self, text: &str) -> Result<Level, Error> {
        Level::new(self.number(text, 0, 64)?)
            .ok_or_else(|| self.error(format!("`{text}` is not a level from 0 to 64")))
    }

    fn note(self, text: &str) -> Result<Note, Error> {
        Note::parse(text).ok_or_else(|| {
            self.error(format!(
                "`{text}` is not a note. Write a letter, `-` or `#`, and an octave: `C-5` or `F#4`"
            ))
        })
    }

    /// Splits `text*3` into `text` and 3. The count is 1 if there is no `*`.
    fn repeat(self, max: usize) -> Result<(&'a str, usize), Error> {
        match self.text.split_once('*') {
            Some((text, count)) => Ok((text, self.number(count, 1, max)?)),
            None => Ok((self.text, 1)),
        }
    }
}

/// How a track plays its chords.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChordMode {
    /// One channel changes between the notes on each tick.
    Arpeggio,
    /// Each note has its own channel.
    Channels,
}

/// The echo of a track, on channels of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Echo {
    /// The delay.
    rows: usize,
    /// The volume of a note that has no volume in its cell.
    volume: Level,
}

/// What a cell of the source text does. A phrase does not know its sound, so the root note of a
/// hit is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Note(Note),
    Chord(Chord),
    /// `x` or `o`: the root note of the sample, moved by a number of semitones.
    Hit {
        semitones: i32,
        half: bool,
    },
    Cut,
    Release,
}

/// `x`
const HIT: Action = Action::Hit {
    semitones: 0,
    half: false,
};
/// `o`
const HALF_HIT: Action = Action::Hit {
    semitones: 0,
    half: true,
};

/// One row of the source text. The default row is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Row {
    action: Option<Action>,
    volume: Option<Level>,
    effect: Option<Effect>,
}

/// One row of a track. A cell with a chord plays its root note.
#[derive(Debug, Clone, Default)]
struct Step {
    at: Position,
    cell: Cell,
    chord: Option<Chord>,
    /// The volume of the sample, if the cell plays a note.
    full: Option<Level>,
}

/// A list of rows that can have open brackets.
struct Rows<T> {
    items: Vec<T>,
    /// The brackets that are open, with the index of the first row in each.
    groups: Vec<(Position, usize)>,
}

struct Phrase {
    name: String,
    rows: Vec<Row>,
}

struct OpenPhrase {
    at: Position,
    name: String,
    /// The first line has an error, so the phrase cannot be used.
    bad_header: bool,
    /// `None` after an error. The parser then ignores the other cells.
    rows: Option<Rows<Row>>,
}

struct OpenTrack {
    source: Source,
    /// The name of the sound.
    name: String,
    channel: Option<u8>,
    at: Position,
    /// `None` if the track does not permit chords.
    chords: Option<ChordMode>,
    /// The event for a channel that has no note in the subsequent chord.
    stop: Event,
    echo: Option<Echo>,
    steps: Rows<Step>,
}

struct OpenPattern {
    at: Position,
    name: String,
    /// The first line has an error, so the pattern cannot be used and `rows` is not known.
    bad_header: bool,
    rows: usize,
    tracks: Vec<OpenTrack>,
    current: Current,
}

/// The track that the next cells belong to.
enum Current {
    /// The pattern has no track at this time.
    None,
    Track(OpenTrack),
    /// A track with a sound that is not known. The parser can examine only the syntax.
    Unknown {
        at: Position,
        rows: Rows<Row>,
    },
    /// A track with an error. The parser ignores the cells until the next track.
    Skip,
}

/// A declaration that continues until a line with `}`.
enum Block {
    Pattern(OpenPattern),
    Phrase(OpenPhrase),
    /// Lines after an unknown declaration. The parser ignores them.
    Unknown,
}

#[derive(Default)]
struct Parser {
    header: Option<(String, u8, u8)>,
    /// The position of the `song` line.
    song_place: Position,
    samples: Vec<Sample>,
    /// The position of each sample.
    sample_places: Vec<Position>,
    instruments: Vec<Instrument>,
    /// The position of each instrument.
    instrument_places: Vec<Position>,
    phrases: Vec<Phrase>,
    patterns: Vec<OpenPattern>,
    order: Vec<usize>,
    open: Option<Block>,
    errors: Vec<Error>,
    /// The names that already caused an error. To use such a name is not a new error.
    broken: Vec<String>,
    /// The file has a `song` line, also if the line has an error.
    has_song: bool,
    /// The file has an `order` line, also if the line has an error.
    has_order: bool,
}

/// The positions of the parts of a [`Song`] in the source text.
#[derive(Debug, Default)]
pub struct Places {
    /// The `song` line.
    pub song: Position,
    /// The declaration of each sample.
    pub samples: Vec<Position>,
    /// The declaration of each instrument.
    pub instruments: Vec<Position>,
    /// The declaration of each pattern.
    pub patterns: Vec<Position>,
    /// The start of each track, with the indexes of its pattern and its track.
    pub tracks: Vec<Vec<Position>>,
    /// Each cell, with the indexes of its pattern, its track and its row. An empty row that is
    /// not in the source text has the default position.
    pub cells: Vec<Vec<Vec<Position>>>,
}

/// Parses the source text of a song.
///
/// After an error, the parser continues at the next track or declaration.
pub fn parse(source: &str) -> Result<(Song, Places), Errors> {
    let mut parser = Parser::default();
    for (index, line) in source.lines().enumerate() {
        let (words, error) = split_words(line, index + 1);
        if let Some((first, rest)) = words.split_first() {
            parser.line(*first, rest);
        }
        if let Some(error) = error {
            // The text without a closing quote can cause more errors on its line.
            parser.errors.retain(|other| other.line != error.line);
            parser.errors.push(error);
        }
    }
    parser.finish(Position {
        line: source.lines().count().max(1),
        column: source.lines().last().unwrap_or_default().chars().count() + 1,
    })
}

impl Parser {
    fn line(&mut self, first: Word, rest: &[Word]) {
        let Some(block) = self.open.take() else {
            return self.declaration(first, rest);
        };
        if self.starts_declaration(first, rest) {
            self.abandon_block(block);
            return self.declaration(first, rest);
        }
        if first.text == "}" {
            self.close_block(block);
            return self.after_block(rest);
        }
        self.open = Some(match block {
            Block::Pattern(open) => Block::Pattern(self.pattern_line(open, first, rest)),
            Block::Phrase(open) => Block::Phrase(self.phrase_line(open, first, rest)),
            Block::Unknown => Block::Unknown,
        });
    }

    /// Tells if a line in a block is a declaration. A phrase or a sound can also have the name of
    /// a keyword.
    fn starts_declaration(&self, first: Word, rest: &[Word]) -> bool {
        KEYWORDS.contains(&first.text)
            && !self.is_broken(first.text)
            && !self.phrases.iter().any(|phrase| phrase.name == first.text)
            && rest
                .first()
                .and_then(|word| track_option(word.text))
                .is_none()
    }

    fn declaration(&mut self, keyword: Word, rest: &[Word]) {
        self.has_song |= keyword.text == "song";
        self.has_order |= keyword.text == "order";
        let result = match keyword.text {
            "song" => self.song(keyword, rest),
            "sample" => self.sample(keyword, rest),
            "instrument" => self.instrument(keyword, rest),
            "phrase" => self.phrase(keyword, rest),
            "pattern" => self.pattern(keyword, rest),
            "order" => self.order(keyword, rest),
            other => Err(keyword.error(format!(
                "unknown declaration `{other}`. Use `song`, `sample`, `instrument`, `phrase`, `pattern` or `order`"
            ))),
        };
        let Err(error) = result else {
            return;
        };
        self.errors.push(error);
        if !matches!(keyword.text, "song" | "order") {
            self.break_name(rest);
        }
        let name = rest.first().map_or("", |word| word.text).to_string();
        match keyword.text {
            "pattern" => {
                self.open = Some(Block::Pattern(OpenPattern {
                    at: keyword.at,
                    name,
                    bad_header: true,
                    rows: MAX_ROWS,
                    tracks: Vec::new(),
                    current: Current::None,
                }));
            }
            "phrase" => {
                self.open = Some(Block::Phrase(OpenPhrase {
                    at: keyword.at,
                    name,
                    bad_header: true,
                    rows: Some(Rows::new()),
                }));
            }
            "song" | "sample" | "instrument" | "order" => {}
            _ => {
                // The unknown word can be a wrong `song` or `order`.
                self.has_song = true;
                self.has_order = true;
                if starts_unknown_block(keyword, rest) {
                    self.open = Some(Block::Unknown);
                }
            }
        }
    }

    /// Prevents more errors for the name in a declaration with an error.
    fn break_name(&mut self, rest: &[Word]) {
        self.broken
            .extend(rest.first().map(|word| word.text.to_string()));
    }

    /// Reports an error in a cell. If the cell looks like a phrase that is not declared, only its
    /// first use is an error.
    fn cell_error(&mut self, word: Word, error: Error) {
        let text = word.text.split('*').next().unwrap_or_default();
        let name = split_transposition(text).map_or(text, |(name, ..)| name);
        let starts_with_note = text.get(..3).and_then(Note::parse).is_some();
        // One letter is probably a note with an error, such as `H-3`.
        if name.len() > 1 && is_name(name) && !starts_with_note && !is_cell(word, text) {
            self.broken.push(name.to_string());
        }
        self.errors.push(error);
    }

    fn is_broken(&self, name: &str) -> bool {
        self.broken.iter().any(|broken| broken == name)
    }

    /// Tells if a cell is a phrase with an error. The number of its rows is not known.
    fn is_broken_phrase(&self, word: Word) -> bool {
        let text = word.text.split(['*', ':', '/']).next().unwrap_or_default();
        let name = match split_transposition(text) {
            Some((name, ..)) if self.is_broken(name) => name,
            _ => text,
        };
        self.is_broken(name)
            && !is_cell(word, text)
            && !self.phrases.iter().any(|phrase| phrase.name == name)
    }

    fn close_block(&mut self, block: Block) {
        match block {
            Block::Pattern(mut open) => {
                self.close_track(&mut open);
                self.close_pattern(open);
            }
            Block::Phrase(open) => {
                let name = open.name.clone();
                match open.close() {
                    Ok(Some(phrase)) => self.phrases.push(phrase),
                    Ok(None) => self.broken.push(name),
                    Err(error) => {
                        self.errors.push(error);
                        self.broken.push(name);
                    }
                }
            }
            Block::Unknown => {}
        }
    }

    /// Closes a block that has no `}`. Its last track or phrase is possibly not complete.
    fn abandon_block(&mut self, block: Block) {
        let (at, kind, name, bad_header) = match &block {
            Block::Pattern(open) => (open.at, "pattern", &open.name, open.bad_header),
            Block::Phrase(open) => (open.at, "phrase", &open.name, open.bad_header),
            Block::Unknown => return,
        };
        // If the first line has an error, it is possibly not the start of a block.
        if !bad_header {
            self.errors.push(at.error(format!(
                "the {kind} `{name}` has no end. Add a line with `}}`"
            )));
        }
        match block {
            Block::Pattern(open) => self.close_pattern(open),
            Block::Phrase(open) => self.broken.push(open.name),
            Block::Unknown => {}
        }
    }

    fn close_pattern(&mut self, open: OpenPattern) {
        if !open.bad_header {
            self.patterns.push(open);
        }
    }

    /// Examines the words after a `}`. If they are a declaration, it is not lost.
    fn after_block(&mut self, rest: &[Word]) {
        let Some((extra, words)) = rest.split_first() else {
            return;
        };
        self.errors
            .push(extra.error("a line with `}` must contain nothing else"));
        if KEYWORDS.contains(&extra.text) {
            self.declaration(*extra, words);
        }
    }

    fn song(&mut self, keyword: Word, rest: &[Word]) -> Result<(), Error> {
        if self.header.is_some() {
            return Err(keyword.error("the file already has a `song` line. Remove one of them"));
        }
        let [title, options @ ..] = rest else {
            return Err(keyword.error("the song has no title. Write `song \"Title\"`"));
        };
        let (mut tempo, mut speed) = (DEFAULT_TEMPO, DEFAULT_SPEED);
        for word in options {
            match word.option()? {
                ("tempo", value) => tempo = word.number(value, 32, 255)?,
                ("speed", value) => speed = word.number(value, 1, 255)?,
                (other, _) => {
                    return Err(word.error(format!(
                        "unknown song option `{other}`. Use `tempo` or `speed`"
                    )))
                }
            }
        }
        self.header = Some((title.quoted()?.to_string(), tempo, speed));
        self.song_place = keyword.at;
        Ok(())
    }

    fn sample(&mut self, keyword: Word, rest: &[Word]) -> Result<(), Error> {
        let [name, path, options @ ..] = rest else {
            return Err(keyword.error("write `sample name \"file.wav\"`"));
        };
        self.check_new_sound(*name)?;
        let mut sample = Sample {
            name: name.text.to_string(),
            path: PathBuf::from(path.quoted()?),
            volume: Level::MAX,
            pan: None,
            looping: Loop::Off,
            root: Note::C5,
        };
        for word in options {
            match word.option()? {
                ("volume", value) => sample.volume = word.level(value)?,
                ("pan", value) => sample.pan = Some(word.level(value)?),
                ("root", value) => sample.root = word.note(value)?,
                ("loop", value) => sample.looping = parse_loop(*word, value)?,
                (other, _) => {
                    return Err(word.error(format!(
                        "unknown sample option `{other}`. Use `volume`, `pan`, `root` or `loop`"
                    )))
                }
            }
        }
        self.samples.push(sample);
        self.sample_places.push(keyword.at);
        Ok(())
    }

    fn instrument(&mut self, keyword: Word, rest: &[Word]) -> Result<(), Error> {
        // The first option ends the list of samples.
        let samples = rest
            .iter()
            .position(|word| word.text.contains('='))
            .unwrap_or(rest.len());
        let (sounds, options) = rest.split_at(samples);
        let [name, samples @ ..] = sounds else {
            return Err(keyword.error(INSTRUMENT_USAGE));
        };
        if samples.is_empty() {
            return Err(keyword.error(INSTRUMENT_USAGE));
        }
        self.check_new_sound(*name)?;
        let has_broken_sample = samples.iter().any(|word| {
            let sample = word.text.split(':').next().unwrap_or_default();
            self.is_broken(sample) && self.source(sample).is_none()
        });
        let mut zones: Vec<Zone> = Vec::new();
        for word in samples.iter().filter(|_| !has_broken_sample) {
            let zone = self.zone(*word, samples.len() == 1).inspect_err(|_| {
                let sample = word.text.split(':').next().unwrap_or_default();
                if self.source(sample).is_none() {
                    self.broken.push(sample.to_string());
                }
            })?;
            if let Some(other) = zones
                .iter()
                .find(|other| zone.low <= other.high && other.low <= zone.high)
            {
                return Err(word.error(format!(
                    "the note `{}` is already in the range of the sample `{}`",
                    zone.low.max(other.low),
                    self.samples[other.sample].name
                )));
            }
            zones.push(zone);
        }
        let mut instrument = Instrument {
            name: name.text.to_string(),
            zones,
            volume: Level::MAX,
            volume_envelope: None,
            pan_envelope: None,
            tone: None,
            fade: DEFAULT_FADE,
            new_note: NewNote::Cut,
            duplicate_check: None,
            volume_swing: 0,
            pan_swing: Level::MIN,
            cutoff: None,
            resonance: None,
        };
        let mut duplicates = None;
        let mut duplicate_action = None;
        for word in options {
            match word.option()? {
                ("volume", value) => instrument.volume = word.level(value)?,
                ("volume-envelope", value) => {
                    instrument.volume_envelope = Some(parse_envelope(*word, value, 0, 64)?)
                }
                ("pan-envelope", value) => {
                    instrument.pan_envelope = Some(parse_envelope(*word, value, -32, 32)?)
                }
                ("pitch-envelope" | "filter-envelope", _) if instrument.tone.is_some() => {
                    return Err(word.error(
                        "an instrument can have only one envelope for the pitch or the filter. Remove one of them",
                    ))
                }
                ("pitch-envelope", value) => {
                    instrument.tone = Some(Tone::Pitch(parse_envelope(*word, value, -32, 32)?))
                }
                ("filter-envelope", value) => {
                    instrument.tone = Some(Tone::Filter(parse_envelope(*word, value, 0, 64)?))
                }
                ("fade", value) => instrument.fade = word.number(value, 0, 256)?,
                ("new-note", value) => instrument.new_note = parse_new_note(*word, value)?,
                ("duplicate", value) => duplicates = parse_duplicates(*word, value)?,
                ("duplicate-action", value) => {
                    duplicate_action = Some((*word, parse_duplicate_action(*word, value)?))
                }
                ("volume-swing", value) => instrument.volume_swing = word.number(value, 0, 100)?,
                ("pan-swing", value) => instrument.pan_swing = word.level(value)?,
                ("cutoff", value) => instrument.cutoff = Some(word.number(value, 0, 127)?),
                ("resonance", value) => instrument.resonance = Some(word.number(value, 0, 127)?),
                (other, _) => {
                    return Err(word.error(format!(
                        "unknown instrument option `{other}`. Use `volume`, `volume-envelope`, `pan-envelope`, `pitch-envelope`, `filter-envelope`, `fade`, `new-note`, `duplicate`, `duplicate-action`, `volume-swing`, `pan-swing`, `cutoff` or `resonance`"
                    )))
                }
            }
        }
        instrument.duplicate_check = match (duplicates, duplicate_action) {
            (None, None) => None,
            (None, Some((word, _))) => {
                return Err(word.error(
                    "`duplicate-action` has no result without a check for duplicates. Add `duplicate=note`, `duplicate=sample` or `duplicate=instrument`, or remove `duplicate-action`",
                ))
            }
            (Some(duplicates), action) => Some(DuplicateCheck {
                duplicates,
                action: action.map_or(DuplicateAction::Cut, |(_, action)| action),
            }),
        };
        if has_broken_sample {
            self.broken.push(instrument.name);
        } else {
            self.instruments.push(instrument);
            self.instrument_places.push(keyword.at);
        }
        Ok(())
    }

    /// Parses `sample` or `sample:low..high`. Only a sample that is alone can have no range.
    fn zone(&self, word: Word, alone: bool) -> Result<Zone, Error> {
        let (name, range) = match word.text.split_once(':') {
            Some((name, range)) => (name, Some(range)),
            None => (word.text, None),
        };
        let sample = self
            .samples
            .iter()
            .position(|sample| sample.name == name)
            .ok_or_else(|| {
                word.error(format!(
                    "unknown sample `{name}`. Declare it before the instrument"
                ))
            })?;
        let Some(range) = range else {
            if alone {
                return Ok(Zone::full(sample));
            }
            return Err(word.error(format!(
                "the instrument has more than one sample. Give a range of notes: `{name}:C-3..B-3`"
            )));
        };
        let (low, high) = range.split_once("..").ok_or_else(|| {
            word.error(format!(
                "`{range}` is not a range of notes. Write `C-3..B-3`, `..B-3` or `C-3..`"
            ))
        })?;
        let zone = Zone {
            sample,
            low: if low.is_empty() {
                Note::MIN
            } else {
                word.note(low)?
            },
            high: if high.is_empty() {
                Note::MAX
            } else {
                word.note(high)?
            },
        };
        if zone.low > zone.high {
            return Err(word.error("the range must start at its lowest note"));
        }
        Ok(zone)
    }

    fn phrase(&mut self, keyword: Word, rest: &[Word]) -> Result<(), Error> {
        let [name, brace] = rest else {
            return Err(keyword.error("write `phrase name {`"));
        };
        if brace.text != "{" {
            return Err(brace.error("the `phrase` line must end with `{`"));
        }
        check_name(*name)?;
        if self.phrases.iter().any(|phrase| phrase.name == name.text) {
            return Err(name.error(format!("the phrase `{}` already exists", name.text)));
        }
        // `C-5` is a note and not the phrase `C` with a transposition.
        let transposed = format!("{}-5", name.text);
        if is_cell(*name, name.text) || is_cell(*name, &transposed) {
            return Err(name.error(format!(
                "`{}` can also be a cell. Use a longer name, such as `riff`",
                name.text
            )));
        }
        if split_transposition(name.text).is_some() {
            return Err(name.error(format!(
                "the end of `{}` is also a transposition. Remove the `-` before the number",
                name.text
            )));
        }
        self.open = Some(Block::Phrase(OpenPhrase {
            at: keyword.at,
            name: name.text.to_string(),
            bad_header: false,
            rows: Some(Rows::new()),
        }));
        Ok(())
    }

    fn phrase_line(&mut self, mut open: OpenPhrase, first: Word, rest: &[Word]) -> OpenPhrase {
        for word in std::iter::once(&first).chain(rest) {
            let Some(rows) = &mut open.rows else {
                break;
            };
            if self.is_broken_phrase(*word) {
                open.rows = None;
                break;
            }
            if let Err(error) = rows.add(*word, |text| read_rows(*word, text, &self.phrases)) {
                self.cell_error(*word, error);
                open.rows = None;
            }
        }
        open
    }

    fn pattern(&mut self, keyword: Word, rest: &[Word]) -> Result<(), Error> {
        let [name, options @ .., brace] = rest else {
            return Err(keyword.error("write `pattern name rows=64 {`"));
        };
        if brace.text != "{" {
            return Err(brace.error("the `pattern` line must end with `{`"));
        }
        check_name(*name)?;
        if self
            .patterns
            .iter()
            .any(|pattern| pattern.name == name.text)
        {
            return Err(name.error(format!("the pattern `{}` already exists", name.text)));
        }
        let mut rows = DEFAULT_ROWS;
        for word in options {
            match word.option()? {
                ("rows", value) => rows = word.number(value, MIN_ROWS, MAX_ROWS)?,
                (other, _) => {
                    return Err(word.error(format!("unknown pattern option `{other}`. Use `rows`")))
                }
            }
        }
        self.open = Some(Block::Pattern(OpenPattern {
            at: keyword.at,
            name: name.text.to_string(),
            bad_header: false,
            rows,
            tracks: Vec::new(),
            current: Current::None,
        }));
        Ok(())
    }

    fn pattern_line(&mut self, mut open: OpenPattern, first: Word, rest: &[Word]) -> OpenPattern {
        let (header, cells) = match split_header(first, rest, open.rows) {
            Ok(parts) => parts,
            Err(error) => {
                self.close_track(&mut open);
                self.errors.push(error);
                open.current = Current::Skip;
                return open;
            }
        };
        let first_cell = header.is_none().then_some(&first);
        if let Some(header) = header {
            self.close_track(&mut open);
            open.current = self.open_track(first, header);
        }
        for word in first_cell.into_iter().chain(cells) {
            if self.is_broken_phrase(*word) {
                open.current = Current::Skip;
            }
            if let Err(error) = self.add_cell(&mut open.current, *word) {
                self.cell_error(*word, error);
                open.current = Current::Skip;
            }
        }
        open
    }

    fn open_track(&mut self, first: Word, header: Header) -> Current {
        let Header {
            name,
            channel,
            chords,
            echo,
        } = header;
        if let Some(source) = self.source(name) {
            return Current::Track(OpenTrack {
                source,
                name: name.to_string(),
                channel,
                at: first.at,
                chords,
                stop: self.stop_event(source),
                echo,
                steps: Rows::new(),
            });
        }
        if !self.is_broken(name) {
            self.errors.push(first.error(format!(
                "unknown sample or instrument `{name}`. Declare it before the pattern"
            )));
            self.broken.push(name.to_string());
        }
        Current::Unknown {
            at: first.at,
            rows: Rows::new(),
        }
    }

    fn add_cell(&self, current: &mut Current, word: Word) -> Result<(), Error> {
        match current {
            Current::None => Err(word
                .error("start the track with the name of a sample or an instrument: `kick: x...`")),
            Current::Track(track) => {
                let sound = match track.source {
                    Source::Sample(index) => Sound::Sample(&self.samples[index]),
                    Source::Instrument(index) => {
                        Sound::Instrument(&self.instruments[index], &self.samples)
                    }
                };
                track.add(word, sound, &self.phrases)
            }
            Current::Unknown { rows, .. } => {
                rows.add(word, |text| read_rows(word, text, &self.phrases))
            }
            Current::Skip => Ok(()),
        }
    }

    fn close_track(&mut self, open: &mut OpenPattern) {
        let result = match std::mem::replace(&mut open.current, Current::None) {
            Current::Track(track) => open
                .check_rows(track.at, &track.steps)
                .and_then(|()| open.check_channel(&track))
                .map(|()| open.tracks.push(track)),
            Current::Unknown { at, rows } => open.check_rows(at, &rows),
            Current::None | Current::Skip => Ok(()),
        };
        self.errors.extend(result.err());
    }

    /// The event that stops a note in the way that is nearest to the `new-note` option.
    fn stop_event(&self, source: Source) -> Event {
        match source {
            Source::Instrument(index) if self.instruments[index].new_note != NewNote::Cut => {
                Event::Release
            }
            _ => Event::Cut,
        }
    }

    fn order(&mut self, keyword: Word, rest: &[Word]) -> Result<(), Error> {
        if rest.is_empty() {
            return Err(keyword.error("the order is empty. Write `order verse*2 chorus`"));
        }
        for word in rest {
            let (name, count) = match word.repeat(MAX_ORDER) {
                Ok(parts) => parts,
                Err(error) => {
                    self.errors.push(error);
                    continue;
                }
            };
            let pattern = self
                .patterns
                .iter()
                .position(|pattern| pattern.name == name);
            let Some(index) = pattern else {
                if !self.is_broken(name) {
                    self.errors.push(word.error(format!(
                        "unknown pattern `{name}`. Declare it before the `order` line"
                    )));
                    self.broken.push(name.to_string());
                }
                continue;
            };
            if self.order.len() + count > MAX_ORDER {
                return Err(word.error(format!(
                    "the order has more than {MAX_ORDER} entries. Use fewer or longer patterns"
                )));
            }
            self.order.extend(std::iter::repeat_n(index, count));
        }
        Ok(())
    }

    /// Samples and instruments share their names, because a track can use both.
    fn source(&self, name: &str) -> Option<Source> {
        let sample = self.samples.iter().position(|sample| sample.name == name);
        let instrument = self
            .instruments
            .iter()
            .position(|instrument| instrument.name == name);
        sample
            .map(Source::Sample)
            .or(instrument.map(Source::Instrument))
    }

    fn check_new_sound(&self, name: Word) -> Result<(), Error> {
        check_name(name)?;
        let kind = match self.source(name.text) {
            None => return Ok(()),
            Some(Source::Sample(_)) => "sample",
            Some(Source::Instrument(_)) => "instrument",
        };
        Err(name.error(format!("the {kind} `{}` already exists", name.text)))
    }

    fn finish(mut self, end: Position) -> Result<(Song, Places), Errors> {
        if let Some(block) = self.open.take() {
            self.abandon_block(block);
        }
        self.errors.sort_by_key(|error| (error.line, error.column));
        let no_song = end.error("the file has no `song` line. Add `song \"Title\"`");
        if !self.has_song {
            self.errors.push(no_song.clone());
        }
        if !self.has_order {
            self.errors
                .push(end.error("the file has no `order` line. Add `order` and pattern names"));
        }
        let mut errors = self.errors.into_iter();
        if let Some(first) = errors.next() {
            return Err(Errors {
                first,
                others: errors.collect(),
            });
        }
        let Some((title, tempo, speed)) = self.header else {
            return Err(no_song.into());
        };

        let places = Places {
            song: self.song_place,
            instruments: self.instrument_places,
            samples: self.sample_places,
            patterns: self.patterns.iter().map(|pattern| pattern.at).collect(),
            tracks: Vec::new(),
            cells: Vec::new(),
        };
        let (patterns, places) = divide_tracks(self.patterns, places);
        let song = Song {
            title,
            tempo,
            speed,
            samples: self.samples,
            instruments: self.instruments,
            patterns,
            order: self.order,
        };
        Ok((song, places))
    }
}

impl OpenPattern {
    /// Checks that a channel has only one cell in each row.
    fn check_channel(&self, track: &OpenTrack) -> Result<(), Error> {
        let Some(number) = track.channel else {
            return Ok(());
        };
        let others = self.tracks.iter().filter(|t| t.channel == track.channel);
        let others: Vec<&OpenTrack> = others.collect();
        for (row, step) in track.steps.items.iter().enumerate() {
            // If the first line of the pattern has an error, the tracks can have different lengths.
            let is_used = |other: &OpenTrack| {
                let step = other.steps.items.get(row);
                step.is_some_and(|step| step.cell != Cell::default())
            };
            let Some(other) = others.iter().find(|other| is_used(other)) else {
                continue;
            };
            if step.cell != Cell::default() {
                return Err(step.at.error(format!(
                    "the track `{}` already has a cell in this row on channel {number}. Move one of the cells to a different row, or use a different channel",
                    other.name
                )));
            }
        }
        Ok(())
    }

    fn check_rows<T: Clone>(&self, at: Position, rows: &Rows<T>) -> Result<(), Error> {
        rows.check_groups()?;
        if self.bad_header || rows.items.len() == self.rows {
            return Ok(());
        }
        Err(at.error(format!(
            "the track has {} rows, but the pattern `{}` has {}",
            rows.items.len(),
            self.name,
            self.rows
        )))
    }
}

impl OpenPhrase {
    /// Gives `None` if the phrase has an error that is already known.
    fn close(self) -> Result<Option<Phrase>, Error> {
        let Some(rows) = self.rows else {
            return Ok(None);
        };
        rows.check_groups()?;
        if self.bad_header {
            return Ok(None);
        }
        if rows.items.is_empty() {
            return Err(self.at.error(format!(
                "the phrase `{}` has no rows. Add cells: `C-5 . . .`",
                self.name
            )));
        }
        Ok(Some(Phrase {
            name: self.name,
            rows: rows.items,
        }))
    }
}

impl<T: Clone> Rows<T> {
    fn new() -> Rows<T> {
        Rows {
            items: Vec::new(),
            groups: Vec::new(),
        }
    }

    /// Adds the rows of a word. `read` gets the text without the number of repeats.
    fn add(
        &mut self,
        word: Word,
        read: impl FnOnce(&str) -> Result<Vec<T>, Error>,
    ) -> Result<(), Error> {
        if word.text == "|" {
            return Ok(());
        }
        if word.text == "[" {
            self.groups.push((word.at, self.items.len()));
            return Ok(());
        }
        let (text, count) = word.repeat(MAX_ROWS)?;
        let start = if text == "]" {
            let (_, start) = self
                .groups
                .pop()
                .ok_or_else(|| word.error("this `]` has no `[`"))?;
            start
        } else {
            let start = self.items.len();
            self.items.extend(read(text)?);
            start
        };

        let length = self.items.len() - start;
        if start + length * count > MAX_ROWS {
            return Err(word.error(format!(
                "there are more than {MAX_ROWS} rows. Divide them into more patterns or phrases"
            )));
        }
        for _ in 1..count {
            self.items.extend_from_within(start..start + length);
        }
        Ok(())
    }

    fn check_groups(&self) -> Result<(), Error> {
        match self.groups.last() {
            Some((at, _)) => Err(at.error("this `[` has no `]`")),
            None => Ok(()),
        }
    }
}

impl OpenTrack {
    fn add(&mut self, word: Word, sound: Sound, phrases: &[Phrase]) -> Result<(), Error> {
        let chords = self.chords;
        self.steps.add(word, |text| {
            read_rows(word, text, phrases)?
                .into_iter()
                .map(|row| {
                    let step = play_row(word, row, sound)?;
                    if let Some(event) = step.cell.event {
                        check_event(word, event, sound)?;
                    }
                    if let Some(chord) = &step.chord {
                        check_chord(word, chord, step.cell, sound, chords)?;
                    }
                    Ok(step)
                })
                .collect()
        })
    }
}

fn check_chord(
    word: Word,
    chord: &Chord,
    cell: Cell,
    sound: Sound,
    chords: Option<ChordMode>,
) -> Result<(), Error> {
    match chords {
        None => Err(word.error(
            "this track does not permit chords. Write `chords=channels` or `chords=arpeggio` after the name of the track: `lead chords=channels: C-5maj`",
        )),
        Some(ChordMode::Arpeggio) if cell.effect.is_some() => Err(word.error(
            "a chord in an arpeggio uses the effect of the cell. Remove the effect, or use `chords=channels`",
        )),
        Some(ChordMode::Arpeggio) if arpeggio(chord).is_none() => Err(word.error(format!(
            "the chord has {} notes, but an arpeggio has a limit of 3. Use `chords=channels`",
            chord.notes().len()
        ))),
        Some(ChordMode::Arpeggio) => Ok(()),
        Some(ChordMode::Channels) => chord
            .notes()
            .iter()
            .try_for_each(|&note| check_event(word, Event::Play(note), sound)),
    }
}

/// The start of a track: `lead chords=channels echo=3,20:`.
struct Header<'a> {
    name: &'a str,
    channel: Option<u8>,
    chords: Option<ChordMode>,
    echo: Option<Echo>,
}

/// Divides a line into the header of a track and its cells. If the line continues a track, it
/// has no header, and `first` is a cell. `rows` is the length of the pattern.
fn split_header<'a, 'b>(
    first: Word<'a>,
    rest: &'b [Word<'a>],
    rows: usize,
) -> Result<(Option<Header<'a>>, &'b [Word<'a>]), Error> {
    let mut header = Header {
        name: first.text,
        channel: None,
        chords: None,
        echo: None,
    };
    if let Some(name) = first.text.strip_suffix(':') {
        if let Some(word) = rest
            .first()
            .filter(|word| track_option(word.text).is_some())
        {
            return Err(word.error(format!(
                "write the option before the colon: `{name} {}:`",
                word.text.trim_end_matches(':')
            )));
        }
        header.name = name;
        return Ok((Some(header), rest));
    }
    if rest
        .first()
        .and_then(|word| track_option(word.text))
        .is_none()
    {
        return Ok((None, rest));
    }

    for (index, word) in rest.iter().enumerate() {
        let Some((option, value)) = track_option(word.text) else {
            return Err(word.error(COLON_USAGE));
        };
        let end = value.strip_suffix(':');
        let value = end.unwrap_or(value);
        let again = match option {
            "channel" => header
                .channel
                .replace(word.number(value, 1, MAX_CHANNELS)?)
                .is_some(),
            "chords" => header
                .chords
                .replace(parse_chord_mode(*word, value)?)
                .is_some(),
            "echo" => header
                .echo
                .replace(parse_echo(*word, value, rows)?)
                .is_some(),
            other => {
                return Err(word.error(format!(
                    "unknown track option `{other}`. Use `channel`, `chords` or `echo`"
                )))
            }
        };
        if again {
            return Err(word.error(format!(
                "the track already has the option `{option}`. Remove one of them"
            )));
        }
        if header.channel.is_some() && (header.chords.is_some() || header.echo.is_some()) {
            return Err(word.error(
                "a track with the option `channel` cannot have the options `chords` and `echo`. Remove `channel`, or write the notes in the cells",
            ));
        }
        if end.is_some() {
            let cells = &rest[index + 1..];
            return match cells
                .first()
                .filter(|word| track_option(word.text).is_some())
            {
                Some(option) => Err(option.error(COLON_USAGE)),
                None => Ok((Some(header), cells)),
            };
        }
    }
    Err(rest[rest.len() - 1].error(COLON_USAGE))
}

/// Splits `name=value`. The cell `==` is not an option, because it has no name.
fn track_option(text: &str) -> Option<(&str, &str)> {
    text.split_once('=').filter(|(name, _)| !name.is_empty())
}

fn parse_chord_mode(word: Word, text: &str) -> Result<ChordMode, Error> {
    match text {
        "arpeggio" => Ok(ChordMode::Arpeggio),
        "channels" => Ok(ChordMode::Channels),
        other => Err(word.error(format!(
            "`{other}` is not a way to play chords. Use `arpeggio` or `channels`"
        ))),
    }
}

/// Parses a number of rows and a volume: `3,14`. The echo must start before the end of the
/// pattern, which has `rows` rows.
fn parse_echo(word: Word, text: &str, rows: usize) -> Result<Echo, Error> {
    let (delay, volume) = text.split_once(',').ok_or_else(|| {
        word.error(format!(
            "`{text}` is not an echo. Write a number of rows and a volume: `echo=3,14`"
        ))
    })?;
    Ok(Echo {
        rows: word.number(delay, 1, rows - 1)?,
        volume: word.level(volume)?,
    })
}

/// Makes the steps of an echo. It has the same number of rows as the track.
///
/// The last rows of the track have no echo, because the next pattern can be different each
/// time. If the track stops its note in these rows, the echo stops on its last row.
fn echo_steps(steps: &[Step], echo: Echo) -> Vec<Step> {
    let (heard, lost) = steps.split_at(steps.len() - echo.rows);
    let mut full = steps
        .iter()
        .find_map(|step| step.full)
        .unwrap_or(Level::MAX);
    let mut out = vec![Step::default(); echo.rows];
    out.extend(heard.iter().map(|step| {
        full = step.full.unwrap_or(full);
        let default = step.full.map(|_| echo.volume);
        let scaled = step
            .cell
            .volume
            .map(|volume| volume.scale(echo.volume, full));
        Step {
            cell: Cell {
                event: step.cell.event,
                volume: scaled.or(default),
                effect: step.cell.effect.filter(|effect| !effect.is_global()),
            },
            ..step.clone()
        }
    }));

    let stop = lost
        .iter()
        .rev()
        .filter_map(|step| step.cell.event)
        .find(|event| !matches!(event, Event::Play(_)));
    if let (Some(event), Some(last)) = (stop, out.last_mut()) {
        *last = Step {
            cell: Cell {
                event: Some(event),
                ..Cell::default()
            },
            ..Step::default()
        };
    }
    out
}

/// The arpeggio effect of a chord with three notes.
fn arpeggio(chord: &Chord) -> Option<Effect> {
    match *chord.intervals() {
        [_, second, third] => Effect::arpeggio(second, third),
        _ => None,
    }
}

/// Writes the arpeggio effect on each row, from a chord to the next note or cut. An effect in
/// the source text replaces the arpeggio on its row.
fn play_arpeggios(steps: &[Step]) -> Vec<Cell> {
    let mut current = None;
    steps
        .iter()
        .map(|step| {
            match step.cell.event {
                Some(Event::Play(_)) => current = step.chord.as_ref().and_then(arpeggio),
                Some(Event::Cut) => current = None,
                Some(Event::Release) | None => {}
            }
            Cell {
                effect: step.cell.effect.or(current),
                ..step.cell
            }
        })
        .collect()
}

/// Divides the tracks of all patterns into channels.
///
/// If a track has `chords=channels`, it has the same number of channels in each pattern. Thus a
/// small chord can stop the notes of a large chord in the previous pattern.
///
/// The second result is `places` with the position of each track and each cell.
fn divide_tracks(patterns: Vec<OpenPattern>, mut places: Places) -> (Vec<Pattern>, Places) {
    let channels = |source: Source, copy: usize| {
        patterns
            .iter()
            .filter_map(|pattern| {
                pattern
                    .tracks
                    .iter()
                    .filter(|t| t.source == source && t.channel.is_none())
                    .nth(copy)
            })
            .filter(|track| track.chords == Some(ChordMode::Channels))
            .flat_map(|track| &track.steps.items)
            .filter_map(|step| step.chord.as_ref())
            .map(|chord| chord.notes().len())
            .max()
            .unwrap_or(1)
    };
    let mut out = Vec::new();
    for pattern in &patterns {
        let (mut tracks, mut track_places, mut cell_places) = (Vec::new(), Vec::new(), Vec::new());
        for (index, track) in pattern.tracks.iter().enumerate() {
            let source = track.source;
            let earlier = &pattern.tracks[..index];
            let copy = earlier
                .iter()
                .filter(|t| t.source == source && t.channel.is_none())
                .count();
            let echo = track.echo.map(|echo| echo_steps(&track.steps.items, echo));
            for steps in std::iter::once(&track.steps.items).chain(&echo) {
                let cells = match track.chords {
                    Some(ChordMode::Channels) => {
                        divide_chords(steps, track.stop, channels(source, copy))
                    }
                    Some(ChordMode::Arpeggio) => vec![play_arpeggios(steps)],
                    None => vec![steps.iter().map(|step| step.cell).collect()],
                };
                let at: Vec<Position> = steps.iter().map(|step| step.at).collect();
                track_places.extend(std::iter::repeat_n(track.at, cells.len()));
                cell_places.extend(std::iter::repeat_n(at, cells.len()));
                tracks.extend(cells.into_iter().map(|cells| Track {
                    source,
                    channel: track.channel,
                    cells,
                }));
            }
        }
        out.push(Pattern {
            name: pattern.name.clone(),
            rows: pattern.rows,
            tracks,
        });
        places.tracks.push(track_places);
        places.cells.push(cell_places);
    }
    (out, places)
}

/// Makes the cells of each channel. `stop` ends the previous note of a channel if the new chord
/// has no note for it.
fn divide_chords(steps: &[Step], stop: Event, channels: usize) -> Vec<Vec<Cell>> {
    let mut out = vec![Vec::with_capacity(steps.len()); channels];
    // The number of channels that play. At the start, a chord of the previous pattern can
    // continue on all of them.
    let mut active = channels;
    for step in steps {
        let playing = match (step.cell.event, &step.chord) {
            (Some(Event::Play(_)), Some(chord)) => chord.notes().len(),
            (Some(Event::Play(_)), None) => 1,
            _ => active,
        };
        for (channel, cells) in out.iter_mut().enumerate() {
            cells.push(if channel == 0 {
                step.cell
            } else if channel < playing {
                playing_cell(step, channel)
            } else {
                stopped_cell(step.cell, (channel < active).then_some(stop))
            });
        }
        active = match step.cell.event {
            Some(Event::Cut) => 0,
            _ => playing,
        };
    }
    out
}

/// The cell of a channel after the first, if the channel plays a note of the chord.
fn playing_cell(step: &Step, channel: usize) -> Cell {
    let note = step
        .chord
        .as_ref()
        .and_then(|chord| chord.notes().get(channel));
    Cell {
        event: note.copied().map(Event::Play).or(step.cell.event),
        volume: step.cell.volume,
        // On more than one channel, a slide of the tempo or the song volume is too large.
        effect: step.cell.effect.filter(|effect| !effect.is_global()),
    }
}

/// The cell of a channel that has no note in the chord. The volume and most effects do not
/// apply, because a released note can continue to sound.
fn stopped_cell(cell: Cell, stop: Option<Event>) -> Cell {
    Cell {
        event: stop,
        volume: None,
        effect: cell
            .effect
            .filter(|effect| effect.is_channel_setting() || (stop.is_some() && effect.is_delay())),
    }
}

/// The sound that plays the cells of a track.
#[derive(Clone, Copy)]
enum Sound<'a> {
    Sample(&'a Sample),
    /// The samples are those of the song. The zones of the instrument have indexes into them.
    Instrument(&'a Instrument, &'a [Sample]),
}

impl<'a> Sound<'a> {
    /// The sample that `x` and `o` play. An instrument with more than one sample has none.
    fn hit_sample(self) -> Option<&'a Sample> {
        match self {
            Sound::Sample(sample) => Some(sample),
            Sound::Instrument(instrument, samples) => match instrument.zones[..] {
                [zone] => samples.get(zone.sample),
                _ => None,
            },
        }
    }

    fn note_sample(self, note: Note) -> Option<&'a Sample> {
        match self {
            Sound::Sample(sample) => Some(sample),
            Sound::Instrument(instrument, samples) => instrument
                .zones
                .iter()
                .find(|zone| zone.contains(note))
                .and_then(|zone| samples.get(zone.sample)),
        }
    }
}

fn check_event(word: Word, event: Event, sound: Sound) -> Result<(), Error> {
    match (event, sound) {
        (Event::Release, Sound::Sample(_)) => Err(word.error(
            "`==` releases a note of an instrument, but this track uses a sample. Use `^^` to cut the note, or declare an `instrument`",
        )),
        (Event::Play(note), Sound::Instrument(instrument, _))
            if !instrument.zones.iter().any(|zone| zone.contains(note)) =>
        {
            Err(word.error(format!(
                "the instrument `{}` has no sample for the note `{note}`. Use a different note, or make the range of a sample larger",
                instrument.name
            )))
        }
        _ => Ok(()),
    }
}

/// Plays a row with the sound of a track.
fn play_row(word: Word, row: Row, sound: Sound) -> Result<Step, Error> {
    let (event, chord, volume) = match row.action {
        None => (None, None, None),
        Some(Action::Cut) => (Some(Event::Cut), None, None),
        Some(Action::Release) => (Some(Event::Release), None, None),
        Some(Action::Note(note)) => (Some(Event::Play(note)), None, None),
        Some(Action::Chord(chord)) => (Some(Event::Play(chord.root())), Some(chord), None),
        Some(Action::Hit { semitones, half }) => {
            let sample = sound.hit_sample().ok_or_else(|| {
                word.error(
                    "`x` and `o` play the root note of a sample, but this instrument has more than one sample. Write a note: `C-3`",
                )
            })?;
            let note = sample
                .root
                .transpose(semitones)
                .ok_or_else(|| transposition_error(word))?;
            (
                Some(Event::Play(note)),
                None,
                half.then(|| sample.volume.half()),
            )
        }
    };
    let full = match event {
        Some(Event::Play(note)) => sound.note_sample(note).map(|sample| sample.volume),
        _ => None,
    };
    Ok(Step {
        at: word.at,
        cell: Cell {
            event,
            volume: row.volume.or(volume),
            effect: row.effect,
        },
        chord,
        full,
    })
}

impl Row {
    /// Moves the note by a number of semitones, if the new note exists.
    fn transpose(&self, by: i32) -> Option<Row> {
        let action = match &self.action {
            Some(Action::Note(note)) => Some(Action::Note(note.transpose(by)?)),
            Some(Action::Chord(chord)) => Some(Action::Chord(chord.transpose(by)?)),
            Some(Action::Hit { semitones, half }) => Some(Action::Hit {
                semitones: semitones.checked_add(by)?,
                half: *half,
            }),
            other => other.clone(),
        };
        Some(Row {
            action,
            ..self.clone()
        })
    }
}

fn transposition_error(word: Word) -> Error {
    word.error(format!(
        "`{}` moves a note out of the range from `{}` to `{}`. Use a smaller number of semitones",
        word.text,
        Note::MIN,
        Note::MAX
    ))
}

/// Reads one word of a track or a phrase: the name of a phrase, or cells.
fn read_rows(word: Word, text: &str, phrases: &[Phrase]) -> Result<Vec<Row>, Error> {
    let find = |name: &str| phrases.iter().find(|phrase| phrase.name == name);
    let head = text.split([':', '/']).next().unwrap_or_default();
    let (phrase, semitones) = match split_transposition(head) {
        Some((name, down, number)) if find(name).is_some() => {
            let number: i32 = word.number(number, 0, i32::from(Note::MAX.number()))?;
            (find(name), if down { -number } else { number })
        }
        _ => (find(head), 0),
    };
    let Some(phrase) = phrase else {
        return parse_rows(word, text);
    };
    if head != text {
        return Err(word.error(format!(
            "a phrase cannot have a volume or an effect. Write `{head}`, and put the volume or the effect in the phrase"
        )));
    }
    phrase
        .rows
        .iter()
        .map(|row| row.transpose(semitones))
        .collect::<Option<_>>()
        .ok_or_else(|| transposition_error(word))
}

/// Splits `riff-5` into the name, `true` for a minus sign, and the digits.
fn split_transposition(text: &str) -> Option<(&str, bool, &str)> {
    let (name, digits) = text.rsplit_once(['+', '-'])?;
    let valid = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit());
    valid.then(|| (name, text[name.len()..].starts_with('-'), digits))
}

/// Tells if the lines after an unknown declaration are also unknown: if it opens a block, or if it
/// is a line of a pattern. A different word is probably a keyword with an error on one line.
fn starts_unknown_block(keyword: Word, rest: &[Word]) -> bool {
    rest.last().is_some_and(|word| word.text == "{")
        || !keyword.text.chars().all(char::is_alphabetic)
        || is_cell(keyword, keyword.text)
}

/// Tells if the text is a cell, or a named effect with incorrect parameters.
fn is_cell(word: Word, text: &str) -> bool {
    Effect::is_named(text) || parse_rows(word, text).is_ok()
}

/// Parses one word with cells. A word such as `x..o` has one cell for each character.
fn parse_rows(word: Word, text: &str) -> Result<Vec<Row>, Error> {
    let rows: Option<Vec<Row>> = text
        .chars()
        .map(|step| {
            parse_hit(step).map(|action| Row {
                action,
                ..Row::default()
            })
        })
        .collect();
    match rows {
        Some(rows) if !rows.is_empty() => Ok(rows),
        _ => Ok(vec![parse_row(word, text)?]),
    }
}

/// Parses `x`, `o` or `.`. Gives `None` for a different character.
fn parse_hit(step: char) -> Option<Option<Action>> {
    match step {
        '.' => Some(None),
        'x' => Some(Some(HIT)),
        'o' => Some(Some(HALF_HIT)),
        _ => None,
    }
}

/// Parses `event:volume/effect`. Each part is optional, but one part must be there.
fn parse_row(word: Word, text: &str) -> Result<Row, Error> {
    let named = !text.contains('/') && Effect::is_named(text);
    if named || Effect::parse(text).is_some() {
        return Ok(Row {
            effect: Some(parse_effect(word, text)?),
            ..Row::default()
        });
    }

    let (text, effect) = match text.split_once('/') {
        Some((text, effect)) => (text, Some(parse_effect(word, effect)?)),
        None => (text, None),
    };
    let (event, volume) = match text.split_once(':') {
        Some((event, volume)) => (event, Some(word.level(volume)?)),
        None => (text, None),
    };
    let action = match event {
        "" if volume.is_none() && effect.is_none() => {
            return Err(word.error("expected a cell before `*`"))
        }
        "" | "." => None,
        "x" => Some(HIT),
        "o" => Some(HALF_HIT),
        "^^" => Some(Action::Cut),
        "==" => Some(Action::Release),
        _ => Some(parse_note(word, event)?),
    };
    Ok(Row {
        action,
        volume,
        effect,
    })
}

fn parse_note(word: Word, text: &str) -> Result<Action, Error> {
    if let Some(chord) = parse_chord(word, text)? {
        return Ok(Action::Chord(chord));
    }
    Note::parse(text).map(Action::Note).ok_or_else(|| {
        word.error(format!(
            "unknown cell `{text}`. Use a note (`C-5`), a chord (`C-5maj`), `x`, `o`, `^^`, `==`, `.`, an effect (`A02` or `speed(2)`), or the name of a phrase"
        ))
    })
}

/// Parses a note with a type of chord: `C-5maj`. Gives `None` if the text does not start with a
/// note, or if there is no text after the note.
fn parse_chord(word: Word, text: &str) -> Result<Option<Chord>, Error> {
    let Some((root, kind)) = text.split_at_checked(3) else {
        return Ok(None);
    };
    match Note::parse(root) {
        Some(root) if !kind.is_empty() => Chord::new(root, kind)
            .map(Some)
            .map_err(|reason| word.error(reason)),
        _ => Ok(None),
    }
}

fn parse_effect(word: Word, text: &str) -> Result<Effect, Error> {
    match Effect::parse(text) {
        Some(effect) => Ok(effect),
        None => Effect::parse_named(text).map_err(|reason| word.error(reason)),
    }
}

fn parse_loop(word: Word, text: &str) -> Result<Loop, Error> {
    if text == "all" {
        return Ok(Loop::All);
    }
    let (start, end) = text.split_once("..").ok_or_else(|| {
        word.error(format!(
            "`{text}` is not a loop. Write `loop=all` or `loop=0..4000`"
        ))
    })?;
    let start = word.number(start, 0, u32::MAX)?;
    let end = word.number(end, 0, u32::MAX)?;
    if start >= end {
        return Err(word.error("the loop must end after its start"));
    }
    Ok(Loop::Range { start, end })
}

/// Parses the points `tick:value`, with commas between them. A point can have the marks
/// `:sustain` and `:loop`.
fn parse_envelope(word: Word, text: &str, min: i8, max: i8) -> Result<Envelope, Error> {
    let mut points: Vec<Point> = Vec::new();
    let (mut sustain, mut looping) = (Vec::new(), Vec::new());
    for (index, text) in (0..).zip(text.split(',')) {
        let mut parts = text.split(':');
        let (Some(tick), Some(value)) = (parts.next(), parts.next()) else {
            return Err(word.error(format!(
                "`{text}` is not a point of an envelope. Write a tick and a value: `0:{max}`"
            )));
        };
        let point = Point {
            tick: word.number(tick, 0, MAX_TICK)?,
            value: word.number(value, min, max)?,
        };
        match points.last() {
            None if point.tick != 0 => {
                return Err(word.error("the first point of an envelope must be at tick 0"))
            }
            Some(last) if point.tick <= last.tick => {
                return Err(word.error(format!(
                    "the point at tick {} must be after tick {}",
                    point.tick, last.tick
                )))
            }
            _ => points.push(point),
        }
        if points.len() > MAX_POINTS {
            return Err(word.error(format!(
                "the envelope has more than {MAX_POINTS} points. Remove some points"
            )));
        }
        for mark in parts {
            match mark {
                "sustain" => sustain.push(index),
                "loop" => looping.push(index),
                other => {
                    return Err(
                        word.error(format!("unknown mark `{other}`. Use `sustain` or `loop`"))
                    )
                }
            }
        }
    }
    if points.len() < 2 {
        return Err(word.error("an envelope must have two points or more"));
    }
    Ok(Envelope {
        points,
        looping: match looping[..] {
            [] => None,
            [first, last] if first < last => Some(Span { first, last }),
            _ => {
                return Err(word.error("write the mark `loop` on two points: the start and the end"))
            }
        },
        sustain: match sustain[..] {
            [] => None,
            [point] => Some(Span {
                first: point,
                last: point,
            }),
            [first, last] if first < last => Some(Span { first, last }),
            _ => return Err(word.error("write the mark `sustain` on one point or on two points")),
        },
    })
}

fn parse_new_note(word: Word, text: &str) -> Result<NewNote, Error> {
    match text {
        "cut" => Ok(NewNote::Cut),
        "continue" => Ok(NewNote::Continue),
        "release" => Ok(NewNote::Release),
        "fade" => Ok(NewNote::Fade),
        other => Err(word.error(format!(
            "unknown new note action `{other}`. Use `cut`, `continue`, `release` or `fade`"
        ))),
    }
}

fn parse_duplicates(word: Word, text: &str) -> Result<Option<Duplicates>, Error> {
    match text {
        "off" => Ok(None),
        "note" => Ok(Some(Duplicates::Note)),
        "sample" => Ok(Some(Duplicates::Sample)),
        "instrument" => Ok(Some(Duplicates::Instrument)),
        other => Err(word.error(format!(
            "unknown check for duplicates `{other}`. Use `off`, `note`, `sample` or `instrument`"
        ))),
    }
}

fn parse_duplicate_action(word: Word, text: &str) -> Result<DuplicateAction, Error> {
    match text {
        "cut" => Ok(DuplicateAction::Cut),
        "release" => Ok(DuplicateAction::Release),
        "fade" => Ok(DuplicateAction::Fade),
        other => Err(word.error(format!(
            "unknown action for duplicates `{other}`. Use `cut`, `release` or `fade`"
        ))),
    }
}

fn is_name(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn check_name(word: Word) -> Result<(), Error> {
    if is_name(word.text) {
        return Ok(());
    }
    Err(word.error(format!(
        "`{}` is not a name. Use only letters, digits, `_` and `-`",
        word.text
    )))
}

/// Splits a line into words and removes the `//` comment.
///
/// Quoted text is one word and keeps its quotes. A `[` is a word of its own, and
/// a `]` starts a new word, thus `[x...]*4` becomes `[`, `x...` and `]*4`.
///
/// If a text has no closing quote, there is an error, and the text is the last word.
fn split_words(line: &str, number: usize) -> (Vec<Word<'_>>, Option<Error>) {
    let mut words = Vec::new();
    let mut start = None;
    let mut quoted = false;
    let word = |from: usize, to: usize| Word {
        text: &line[from..to],
        at: Position {
            line: number,
            column: line[..from].chars().count() + 1,
        },
    };

    for (index, c) in line.char_indices() {
        if quoted {
            quoted = c != '"';
            continue;
        }
        let comment = line[index..].starts_with("//");
        if comment || c.is_whitespace() || c == '[' || c == ']' {
            words.extend(start.take().map(|from| word(from, index)));
        }
        if comment {
            return (words, None);
        }
        match c {
            '[' => words.push(word(index, index + 1)),
            _ if c.is_whitespace() => {}
            _ => {
                quoted = c == '"';
                start.get_or_insert(index);
            }
        }
    }
    let last = start.map(|from| word(from, line.len()));
    words.extend(last);
    let error = last
        .filter(|_| quoted)
        .map(|word| word.error("the text has no closing quote"));
    (words, error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses a song without the positions of its parts. Gives only the first error.
    fn parse(source: &str) -> Result<Song, Error> {
        super::parse(source)
            .map(|(song, _)| song)
            .map_err(|errors| errors.first)
    }

    fn cells(track: &str) -> Result<Vec<Cell>, Error> {
        let source = format!(
            "song \"T\"\nsample s \"s.wav\" volume=40 root=A-4\npattern p rows=32 {{\ns: {track}\n}}\norder p"
        );
        parse(&source).map(|song| song.patterns[0].tracks[0].cells.clone())
    }

    fn play(note: &str) -> Cell {
        Cell {
            event: Note::parse(note).map(Event::Play),
            ..Cell::default()
        }
    }

    #[test]
    fn parses_a_complete_song() {
        let song = parse(concat!(
            "// A comment\n",
            "song \"Winter // night\" tempo=140 speed=3\n",
            "sample kick \"a b/kick.wav\"\n",
            "sample bass \"bass.wav\" volume=48 pan=16 root=A-3 loop=10..200 // tail\n",
            "pattern verse rows=32 {\n",
            "  kick: [x...]*4\n",
            "        [x.x.]*4\n",
            "  bass: C-3 .*31\n",
            "}\n",
            "pattern empty {\n",
            "}\n",
            "order verse*2 empty\n",
        ))
        .unwrap();

        assert_eq!(song.title, "Winter // night");
        assert_eq!((song.tempo, song.speed), (140, 3));
        assert_eq!(song.order, [0, 0, 1]);
        assert_eq!(song.samples[0].path, PathBuf::from("a b/kick.wav"));
        let bass = &song.samples[1];
        assert_eq!(bass.volume.value(), 48);
        assert_eq!(bass.pan.map(Level::value), Some(16));
        assert_eq!(bass.root.number(), 45);
        assert_eq!(
            bass.looping,
            Loop::Range {
                start: 10,
                end: 200
            }
        );
        assert_eq!(song.patterns[0].tracks.len(), 2);
        let hits: Vec<usize> = song.patterns[0].tracks[0]
            .cells
            .iter()
            .enumerate()
            .filter_map(|(row, cell)| cell.event.map(|_| row))
            .collect();
        assert_eq!(hits, [0, 4, 8, 12, 16, 18, 20, 22, 24, 26, 28, 30]);
        assert_eq!(song.patterns[1].rows, 64);
    }

    #[test]
    fn parses_cells() {
        let level = |value| Level::new(value);
        let cases = [
            ("C-3", play("C-3")),
            ("x", play("A-4")),
            (
                "o",
                Cell {
                    volume: level(20),
                    ..play("A-4")
                },
            ),
            (
                "D#5:32/H63",
                Cell {
                    volume: level(32),
                    effect: Effect::parse("H63"),
                    ..play("D#5")
                },
            ),
            (
                "^^",
                Cell {
                    event: Some(Event::Cut),
                    ..Cell::default()
                },
            ),
            (
                "A02",
                Cell {
                    effect: Effect::parse("A02"),
                    ..Cell::default()
                },
            ),
            (
                "D#5:32/vibrato(6,3)",
                Cell {
                    volume: level(32),
                    effect: Effect::parse("H63"),
                    ..play("D#5")
                },
            ),
            (
                "speed(2)",
                Cell {
                    effect: Effect::parse("A02"),
                    ..Cell::default()
                },
            ),
            (
                "loop-start",
                Cell {
                    effect: Effect::parse("SB0"),
                    ..Cell::default()
                },
            ),
            (
                ":10",
                Cell {
                    volume: level(10),
                    ..Cell::default()
                },
            ),
        ];
        for (text, expected) in cases {
            let parsed = cells(&format!("{text} | .*31")).unwrap();
            assert_eq!(parsed[0], expected, "{text}");
            assert_eq!(parsed[1], Cell::default(), "{text}");
        }
    }

    /// Parses an instrument `i` and gives the reason of an error.
    fn instrument(options: &str) -> Result<Instrument, String> {
        let source = format!(
            "song \"T\"\nsample s \"s.wav\"\ninstrument i s {options}\npattern p {{\n}}\norder p"
        );
        parse(&source)
            .map(|song| song.instruments[0].clone())
            .map_err(|error| error.to_string())
    }

    #[test]
    fn parses_an_instrument() {
        let point = |tick, value| Point { tick, value };
        assert_eq!(
            instrument("volume=20 volume-envelope=0:0,6:64:sustain,90:0 pan-envelope=0:-32:loop,20:32:loop:sustain,40:0:sustain filter-envelope=0:64,9999:8 fade=32 new-note=release duplicate=sample duplicate-action=fade volume-swing=15 pan-swing=8 cutoff=90 resonance=40"),
            Ok(Instrument {
                name: "i".to_string(),
                zones: vec![Zone::full(0)],
                volume: Level::new(20).unwrap(),
                volume_envelope: Some(Envelope {
                    points: vec![point(0, 0), point(6, 64), point(90, 0)],
                    looping: None,
                    sustain: Some(Span { first: 1, last: 1 }),
                }),
                pan_envelope: Some(Envelope {
                    points: vec![point(0, -32), point(20, 32), point(40, 0)],
                    looping: Some(Span { first: 0, last: 1 }),
                    sustain: Some(Span { first: 1, last: 2 }),
                }),
                tone: Some(Tone::Filter(Envelope {
                    points: vec![point(0, 64), point(9999, 8)],
                    looping: None,
                    sustain: None,
                })),
                fade: 32,
                new_note: NewNote::Release,
                duplicate_check: Some(DuplicateCheck {
                    duplicates: Duplicates::Sample,
                    action: DuplicateAction::Fade,
                }),
                volume_swing: 15,
                pan_swing: Level::new(8).unwrap(),
                cutoff: Some(90),
                resonance: Some(40),
            })
        );
    }

    #[test]
    fn reports_instrument_errors() {
        let too_many = (0..26).map(|n| format!("{n}:1")).collect::<Vec<_>>();
        let too_many = format!("volume-envelope={}", too_many.join(","));
        let cases = [
            ("attack=3", "unknown instrument option `attack`"),
            ("volume-envelope=64", "`64` is not a point of an envelope"),
            ("volume-envelope=0:64", "an envelope must have two points"),
            (
                "volume-envelope=1:64,2:0",
                "the first point of an envelope must be at tick 0",
            ),
            (
                "volume-envelope=0:64,9:1,9:0",
                "the point at tick 9 must be after tick 9",
            ),
            (
                "volume-envelope=0:64,9:-1",
                "`-1` is not a whole number from 0 to 64",
            ),
            (
                "pitch-envelope=0:0,9:33",
                "`33` is not a whole number from -32 to 32",
            ),
            ("volume-envelope=0:64,9:0:hold", "unknown mark `hold`"),
            (
                "volume-envelope=0:64,9:0:loop",
                "write the mark `loop` on two points",
            ),
            (
                "volume-envelope=0:9:sustain,1:9:sustain,2:9:sustain",
                "write the mark `sustain` on one point or on two points",
            ),
            (&too_many, "the envelope has more than 25 points"),
            ("volume=65", "`65` is not a whole number from 0 to 64"),
            ("fade=257", "`257` is not a whole number from 0 to 256"),
            ("new-note=stop", "unknown new note action `stop`"),
            ("duplicate=pitch", "unknown check for duplicates `pitch`"),
            (
                "duplicate-action=stop",
                "unknown action for duplicates `stop`",
            ),
            (
                "duplicate-action=cut",
                "`duplicate-action` has no result without a check for duplicates",
            ),
            (
                "duplicate-action=fade duplicate=off",
                "`duplicate-action` has no result without a check for duplicates",
            ),
            (
                "volume-swing=101",
                "`101` is not a whole number from 0 to 100",
            ),
            ("pan-swing=65", "`65` is not a whole number from 0 to 64"),
            ("cutoff=128", "`128` is not a whole number from 0 to 127"),
        ];
        for (options, reason) in cases {
            let error = instrument(options).unwrap_err();
            assert!(
                error.starts_with(&format!("3:16: {reason}")),
                "{options}: {error}"
            );
        }
        let error = instrument("pitch-envelope=0:0,9:1 filter-envelope=0:0,9:1").unwrap_err();
        assert!(
            error.starts_with(
                "3:39: an instrument can have only one envelope for the pitch or the filter"
            ),
            "{error}"
        );
    }

    /// Parses an instrument with the samples `a` and `b`, and one track that uses it.
    fn split(samples: &str, track: &str) -> Result<Song, String> {
        parse(&format!(
            "song \"T\"\nsample a \"a\"\nsample b \"b\" root=C-3\ninstrument i {samples} fade=9\npattern p rows=32 {{\ni: {track} | .*31\n}}\norder p"
        ))
        .map_err(|error| error.to_string())
    }

    #[test]
    fn parses_the_ranges_of_an_instrument() {
        let zone = |sample, low, high| Zone {
            sample,
            low: Note::parse(low).unwrap(),
            high: Note::parse(high).unwrap(),
        };
        let cases = [
            ("a", vec![zone(0, "C-0", "B-9")]),
            ("a:C-4..C-4", vec![zone(0, "C-4", "C-4")]),
            (
                "b:..G#2 a:C-3..",
                vec![zone(1, "C-0", "G#2"), zone(0, "C-3", "B-9")],
            ),
        ];
        for (samples, expected) in cases {
            let song = split(samples, ".").unwrap();
            assert_eq!(song.instruments[0].zones, expected, "{samples}");
            assert_eq!(song.instruments[0].fade, 9);
        }
        for cell in ["G#2", "C-3:9/H63", "^^", "==", ".", "A02", ":20"] {
            assert!(split("b:..G#2 a:C-3..", cell).is_ok(), "{cell}");
        }
    }

    #[test]
    fn reports_range_errors() {
        let ranges = "a:..B-3 b:D-4..";
        let cases = [
            ("a b", ".", "4:14: the instrument has more than one sample. Give a range of notes: `a:C-3..B-3`"),
            ("a:C-3", ".", "4:14: `C-3` is not a range of notes"),
            ("a:..H-3", ".", "4:14: `H-3` is not a note"),
            ("a:D-3..C-3", ".", "4:14: the range must start at its lowest note"),
            ("a:..C-4 b:A#3..", ".", "4:22: the note `A#3` is already in the range of the sample `a`"),
            ("c:..C-4", ".", "4:14: unknown sample `c`"),
            (ranges, "C-4", "6:4: the instrument `i` has no sample for the note `C-4`"),
            (ranges, "C#4:9/H63", "6:4: the instrument `i` has no sample for the note `C#4`"),
            ("b:C-5..", "x", "6:4: the instrument `i` has no sample for the note `C-3`"),
            (ranges, "x", "6:4: `x` and `o` play the root note of a sample"),
            (ranges, "o/Q03", "6:4: `x` and `o` play the root note of a sample"),
            (ranges, ".x..", "6:4: `x` and `o` play the root note of a sample"),
        ];
        for (samples, track, expected) in cases {
            let error = split(samples, track).unwrap_err();
            assert!(error.starts_with(expected), "{samples} {track}: {error}");
        }
    }

    #[test]
    fn releases_only_an_instrument() {
        let song = |track: &str| {
            parse(&format!(
                "song \"T\"\nsample s \"s.wav\" root=A-4 volume=40\ninstrument i s\npattern p rows=32 {{\n{track} .*29\n}}\norder p"
            ))
        };
        let track = song("i: x == o").unwrap().patterns[0].tracks[0].clone();
        assert_eq!(track.source, Source::Instrument(0));
        assert_eq!(track.cells[0], play("A-4"));
        assert_eq!(track.cells[1].event, Some(Event::Release));
        assert_eq!(track.cells[2].volume, Level::new(20));

        let error = song("s: x == o").unwrap_err().to_string();
        assert!(
            error.starts_with("5:6: `==` releases a note of an instrument"),
            "{error}"
        );
    }

    /// Gives the cells of each channel that a track uses. `x` has the note `A-4`.
    fn channels(sound: &str, header: &str, track: &str) -> Result<Vec<Vec<Cell>>, String> {
        parse(&format!(
            "song \"T\"\nsample s \"s.wav\" root=A-4\ninstrument i s {sound}\npattern p rows=32 {{\n{header}: {track}\n}}\norder p"
        ))
        .map(|song| song.patterns[0].tracks.iter().map(|track| track.cells.clone()).collect())
        .map_err(|error| error.to_string())
    }

    #[test]
    fn plays_a_chord_as_an_arpeggio() {
        let cases = [
            ("A-4min .*31", "A-4/J37 J37*31"),
            // A note and a cut end the arpeggio. A release does not.
            ("C-5maj:20 . C-5 . .*28", "C-5:20/J47 J47 C-5 . .*28"),
            ("C-5maj ^^ .*30", "C-5/J47 ^^ .*30"),
            ("C-5sus4 == .*30", "C-5/J57 ==/J57 J57*30"),
            // An effect replaces the arpeggio on its row.
            ("C-5dim D04 :9 .*29", "C-5/J36 D04 :9/J36 J36*29"),
            ("[C-5aug . x .]*8", "[C-5/J48 J48 x .]*8"),
        ];
        for (track, expected) in cases {
            assert_eq!(
                channels("", "i chords=arpeggio", track),
                channels("", "i", expected),
                "{track}"
            );
        }
    }

    #[test]
    fn plays_a_chord_on_more_than_one_channel() {
        let cases: [(&str, &[&str]); 6] = [
            ("C-5min .*31", &["C-5 .*31", "D#5 .*31", "G-5 .*31"]),
            (
                "C-5maj7:20/H84 . .*30",
                &[
                    "C-5:20/H84 .*31",
                    "E-5:20/H84 .*31",
                    "G-5:20/H84 .*31",
                    "B-5:20/H84 .*31",
                ],
            ),
            // Cells without a note apply to all channels.
            (
                "C-5maj :9 D04 == ^^ .*27",
                &[
                    "C-5 :9 D04 == ^^ .*27",
                    "E-5 :9 D04 == ^^ .*27",
                    "G-5 :9 D04 == ^^ .*27",
                ],
            ),
            // A channel without a new note stops.
            (
                "C-5maj x:9/H84 .*30",
                &["C-5 A-4:9/H84 .*30", "E-5 ^^ .*30", "G-5 ^^ .*30"],
            ),
            // An effect on the full song is on one channel only.
            (
                "C-5maj/T01 W01 .*30",
                &["C-5/T01 W01 .*30", "E-5 .*31", "G-5 .*31"],
            ),
            ("C-5 .*31", &["C-5 .*31"]),
        ];
        for (track, expected) in cases {
            let expected: Vec<Vec<Cell>> = expected
                .iter()
                .flat_map(|track| channels("", "i", track).unwrap())
                .collect();
            assert_eq!(
                channels("", "i chords=channels", track),
                Ok(expected),
                "{track}"
            );
        }
    }

    #[test]
    fn applies_a_cell_only_to_the_channels_that_play() {
        let cases: [(&str, &[&str]); 6] = [
            // The notes that a smaller chord releases keep their volume and pitch.
            (
                "C-5maj D-5 :40 D04 H84 == ^^ .*25",
                &[
                    "C-5 D-5 :40 D04 H84 == ^^ .*25",
                    "E-5 == .*30",
                    "G-5 == .*30",
                ],
            ),
            // A channel stops one time. The first note also stops a chord of the previous pattern.
            (
                "[C-5 .]*2 C-5maj .*27",
                &["[C-5 .]*2 C-5 .*27", "== .*3 E-5 .*27", "== .*3 G-5 .*27"],
            ),
            // Before the first note, a chord of the previous pattern can play.
            (
                ":20 ^^ :30 C-5maj .*28",
                &[
                    ":20 ^^ :30 C-5 .*28",
                    ":20 ^^ . E-5 .*28",
                    ":20 ^^ . G-5 .*28",
                ],
            ),
            // A released chord keeps its channels.
            (
                "C-5maj == :20 D-5 .*28",
                &[
                    "C-5 == :20 D-5 .*28",
                    "E-5 == :20 == .*28",
                    "G-5 == :20 == .*28",
                ],
            ),
            // The settings of a channel also apply to the next chord.
            (
                "C-5maj D-5/M20 :9/X80 Z40 S71 .*27",
                &[
                    "C-5 D-5/M20 :9/X80 Z40 S71 .*27",
                    "E-5 ==/M20 X80 Z40 S71 .*27",
                    "G-5 ==/M20 X80 Z40 S71 .*27",
                ],
            ),
            // A late note stops the other channels at the same time.
            (
                "C-5maj D-5/SD2 C-5maj D-5/S70 .*28",
                &[
                    "C-5 D-5/SD2 C-5 D-5/S70 .*28",
                    "E-5 ==/SD2 E-5 ==/S70 .*28",
                    "G-5 ==/SD2 G-5 ==/S70 .*28",
                ],
            ),
        ];
        for (track, expected) in cases {
            let sound = "new-note=release";
            let expected: Vec<Vec<Cell>> = expected
                .iter()
                .flat_map(|track| channels(sound, "i", track).unwrap())
                .collect();
            assert_eq!(
                channels(sound, "i chords=channels", track),
                Ok(expected),
                "{track}"
            );
        }
    }

    #[test]
    fn stops_the_chord_of_a_different_pattern() {
        let song = parse(concat!(
            "song \"T\"\nsample s \"s.wav\"\n",
            "pattern a rows=32 {\ns chords=channels: A-4min7 .*31\n}\n",
            "pattern b rows=32 {\ns chords=channels: F-4maj .*31\ns: x .*31\n}\n",
            "order a b",
        ))
        .unwrap();
        let first: Vec<_> = song.patterns[1]
            .tracks
            .iter()
            .map(|track| track.cells[0])
            .collect();
        let cut = Cell {
            event: Some(Event::Cut),
            ..Cell::default()
        };
        assert_eq!(
            first,
            [play("F-4"), play("A-4"), play("C-5"), cut, play("C-5")]
        );
    }

    #[test]
    fn releases_a_channel_without_a_new_note() {
        for new_note in ["continue", "release", "fade"] {
            let sound = format!("new-note={new_note}");
            let parsed = channels(&sound, "i chords=channels", "C-5maj C-5 .*30").unwrap();
            assert_eq!(parsed[2][1].event, Some(Event::Release), "{new_note}");
        }
    }

    #[test]
    fn reports_chord_errors() {
        let cases = [
            ("i", "C-5maj", "5:4: this track does not permit chords"),
            (
                "i chords=arpeggio",
                "C-5maj7",
                "5:20: the chord has 4 notes, but an arpeggio has a limit of 3",
            ),
            (
                "i chords=arpeggio",
                "C-5maj/H84",
                "5:20: a chord in an arpeggio uses the effect of the cell",
            ),
            (
                "i chords=channels",
                "C-5major",
                "5:20: `major` is not a type of chord. Use one of these types: `maj`, `min`",
            ),
            (
                "i chords=channels",
                "A-9maj",
                "5:20: the chord `A-9maj` has a note higher than `B-9`",
            ),
            (
                "i chords=strum",
                "C-5maj",
                "5:3: `strum` is not a way to play chords",
            ),
            ("i mode=channels", "x", "5:3: unknown track option `mode`"),
            (
                "i: chords=channels",
                "x",
                "5:4: write the option before the colon: `i chords=channels:`",
            ),
            (
                "i chords=channels ",
                "x",
                "5:19: write a colon after the last option",
            ),
        ];
        for (header, track, expected) in cases {
            let error = channels("", header, &format!("{track} .*31")).unwrap_err();
            assert!(error.starts_with(expected), "{header} {track}: {error}");
        }

        let error = parse("song \"T\"\nsample a \"a\"\ninstrument i a:..C-4\npattern p rows=32 {\ni chords=channels: C-4maj .*31\n}\norder p")
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("5:20: the instrument `i` has no sample for the note `E-4`"),
            "{error}"
        );
    }

    #[test]
    fn continues_a_track_that_starts_a_line_with_a_release() {
        let parsed = channels("", "i", "x .*15\n== == .*14").unwrap();
        assert_eq!(parsed[0][16].event, Some(Event::Release));
        assert_eq!(parsed[0][17].event, Some(Event::Release));
    }

    /// Gives the cells of each channel of a track of the instrument `i`, after some phrases.
    fn with_phrases(phrases: &str, header: &str, track: &str) -> Result<Vec<Vec<Cell>>, String> {
        parse(&format!(
            "song \"T\"\nsample s \"s.wav\" root=A-4 volume=40\ninstrument i s\n{phrases}\npattern p rows=32 {{\n{header}: {track}\n}}\norder p"
        ))
        .map(|song| song.patterns[0].tracks.iter().map(|track| track.cells.clone()).collect())
        .map_err(|error| error.to_string())
    }

    #[test]
    fn plays_a_phrase() {
        let riff = "phrase riff {\nC-5 . | [E-5:20/H84\n==]*2\n}";
        let cases = [
            (riff, "riff .*26", "C-5 . [E-5:20/H84 ==]*2 .*26"),
            (riff, "riff+5 .*26", "F-5 . [A-5:20/H84 ==]*2 .*26"),
            (riff, "riff-12*2 .*20", "[C-4 . [E-4:20/H84 ==]*2]*2 .*20"),
            (riff, "[riff .]*4 .*4", "[C-5 . [E-5:20/H84 ==]*2 .]*4 .*4"),
            // The sound of the track gives the root note and the volume of a hit.
            (
                "phrase hits {\nxo ^^\n}",
                "hits+3 .*29",
                "C-5 C-5:20 ^^ .*29",
            ),
            // A phrase can use other phrases.
            (
                "phrase a {\nx C-5\n}\nphrase b-side {\na+2 a\n}",
                "b-side-1 .*28",
                "A#4 C#5 G#4 B-4 .*28",
            ),
        ];
        for (phrases, track, expected) in cases {
            assert_eq!(
                with_phrases(phrases, "i", track),
                with_phrases("", "i", expected),
                "{track}"
            );
        }
        assert_eq!(
            with_phrases("phrase c {\nC-5maj .\n}", "i chords=channels", "c+2 .*30"),
            with_phrases("", "i chords=channels", "D-5maj .*31")
        );
    }

    #[test]
    fn checks_the_notes_of_a_phrase_after_the_transposition() {
        let song = |cells: &str| {
            parse(&format!(
                "song \"T\"\nsample a \"a\"\ninstrument i a:..B-4\nphrase riff {{\nC-5\n}}\npattern p rows=32 {{\ni: {cells} .*31\n}}\norder p"
            ))
            .map_err(|error| error.to_string())
        };
        assert!(song("riff-1").is_ok());
        let error = song("riff").unwrap_err();
        assert!(
            error.starts_with("8:4: the instrument `i` has no sample for the note `C-5`"),
            "{error}"
        );
    }

    #[test]
    fn reports_phrase_errors() {
        let riff = "phrase riff {\nC-5\n}";
        let cases = [
            ("phrase riff", "x", "4:1: write `phrase name {`"),
            (
                "phrase riff x",
                "x",
                "4:13: the `phrase` line must end with `{`",
            ),
            (
                "phrase riff {\n}",
                "x",
                "4:1: the phrase `riff` has no rows",
            ),
            ("phrase riff {\n[x\n}", "x", "5:1: this `[` has no `]`"),
            ("phrase riff {\nH-3\n}", "x", "5:1: unknown cell `H-3`"),
            ("phrase riff {\nriff\n}", "x", "5:1: unknown cell `riff`"),
            (
                "phrase riff {\nx*200 x\n}",
                "x",
                "5:7: there are more than 200 rows",
            ),
            ("phrase xo {", "x", "4:8: `xo` can also be a cell"),
            ("phrase A02 {", "x", "4:8: `A02` can also be a cell"),
            ("phrase vibrato {", "x", "4:8: `vibrato` can also be a cell"),
            ("phrase C {", "x", "4:8: `C` can also be a cell"),
            (
                "phrase riff-2 {",
                "x",
                "4:8: the end of `riff-2` is also a transposition",
            ),
            (
                "phrase riff {\nC-5\n}\nphrase riff {",
                "x",
                "7:8: the phrase `riff` already exists",
            ),
            (riff, "rif+2", "8:4: unknown cell `rif+2`"),
            (
                riff,
                "riff+120",
                "8:4: `120` is not a whole number from 0 to 119",
            ),
            (
                riff,
                "riff+60",
                "8:4: `riff+60` moves a note out of the range",
            ),
            (
                riff,
                "riff-61",
                "8:4: `riff-61` moves a note out of the range",
            ),
            (
                riff,
                "riff:20",
                "8:4: a phrase cannot have a volume or an effect",
            ),
            (
                riff,
                "riff+2/H84",
                "8:4: a phrase cannot have a volume or an effect",
            ),
            (
                "phrase hit {\nx\n}",
                "hit+119",
                "8:4: `hit+119` moves a note out of",
            ),
        ];
        for (phrases, track, expected) in cases {
            let error = with_phrases(phrases, "i", &format!("{track} .*31")).unwrap_err();
            assert!(error.starts_with(expected), "{phrases} {track}: {error}");
        }
        let error = parse("song \"T\"\nphrase riff {").unwrap_err().to_string();
        assert!(
            error.starts_with("2:1: the phrase `riff` has no end"),
            "{error}"
        );
    }

    #[test]
    fn makes_an_echo() {
        let cases: [(&str, &str, &[&str]); 7] = [
            (
                "i echo=3,14",
                "C-5 . D-5/H84 .*29",
                &["C-5 . D-5/H84 .*29", ". . . C-5:14 . D-5:14/H84 .*26"],
            ),
            // The volume of the sample is 40. A cell with a volume keeps its proportion.
            (
                "i echo=1,14",
                "C-5:20 o :40 T80 .*28",
                &["C-5:20 o :40 T80 .*28", ". C-5:7 A-4:7 :14 .*28"],
            ),
            // The echo of the last rows is lost, but not the end of a note.
            ("i echo=2,14", ".*30 C-5 .", &[".*30 C-5 .", ".*32"]),
            (
                "i echo=2,14",
                ".*28 C-5 D-5 . ^^",
                &[".*28 C-5 D-5 . ^^", ".*30 C-5:14 ^^"],
            ),
            // A note after the stop does not keep the echo of the previous note.
            (
                "i echo=2,14",
                "C-5 .*29 ^^ E-5",
                &["C-5 .*29 ^^ E-5", ". . C-5:14 .*28 ^^"],
            ),
            (
                "i chords=arpeggio echo=1,10",
                "C-5maj .*31",
                &["C-5/J47 J47*31", ". C-5:10/J47 J47*30"],
            ),
            (
                "i echo=1,10 chords=channels",
                "C-5maj .*31",
                &[
                    "C-5 .*31",
                    "E-5 .*31",
                    "G-5 .*31",
                    ". C-5:10 .*30",
                    ". E-5:10 .*30",
                    ". G-5:10 .*30",
                ],
            ),
        ];
        for (header, track, expected) in cases {
            let expected: Vec<Vec<Cell>> = expected
                .iter()
                .flat_map(|track| with_phrases("", "i", track).unwrap())
                .collect();
            assert_eq!(
                with_phrases("", header, track),
                Ok(expected),
                "{header} {track}"
            );
        }
    }

    #[test]
    fn reports_echo_errors() {
        let cases = [
            ("i echo=3", "6:3: `3` is not an echo"),
            ("i echo=0,14", "6:3: `0` is not a whole number from 1 to 31"),
            (
                "i echo=32,14",
                "6:3: `32` is not a whole number from 1 to 31",
            ),
            (
                "i echo=3,65",
                "6:3: `65` is not a whole number from 0 to 64",
            ),
            (
                "i echo=3,1 echo=4,1",
                "6:12: the track already has the option `echo`",
            ),
            (
                "i: echo=3,14",
                "6:4: write the option before the colon: `i echo=3,14:`",
            ),
            (
                "i chords=channels: echo=3,14",
                "6:20: write a colon after the last option",
            ),
            ("i echo=3,14 x", "6:13: write a colon after the last option"),
        ];
        for (header, expected) in cases {
            let error = with_phrases("", header, "x .*31").unwrap_err();
            assert!(error.starts_with(expected), "{header}: {error}");
        }
    }

    /// Parses tracks that start in line 5. `s` is a sample and `i` is an instrument.
    fn numbered(tracks: &str) -> Result<Vec<(Option<u8>, Source)>, String> {
        parse(&format!(
            "song \"T\"\nsample s \"s.wav\"\ninstrument i s\npattern p rows=32 {{\n{tracks}\n}}\norder p"
        ))
        .map(|song| {
            let tracks = song.patterns[0].tracks.iter();
            tracks.map(|track| (track.channel, track.source)).collect()
        })
        .map_err(|error| error.to_string())
    }

    #[test]
    fn puts_tracks_with_different_sounds_on_one_channel() {
        let tracks = "s channel=3: x . . ^^ .*28\ni channel=3: . x == . .*28\ns channel=64: x .*31\ns: x .*31";
        assert_eq!(
            numbered(tracks).unwrap(),
            [
                (Some(3), Source::Sample(0)),
                (Some(3), Source::Instrument(0)),
                (Some(64), Source::Sample(0)),
                (None, Source::Sample(0)),
            ]
        );
    }

    #[test]
    fn checks_a_channel_in_a_pattern_with_an_incorrect_first_line() {
        let source = "song \"T\"\nsample s \"s\"\npattern p rows=1 {\ns channel=1: x .\ns channel=1: . . x\n}\norder p";
        assert_errors(source, &["3:11: `1` is not a whole number"]);
    }

    #[test]
    fn reports_channel_errors() {
        let cases = [
            (
                "s channel=0: .*32",
                "5:3: `0` is not a whole number from 1 to 64",
            ),
            (
                "s channel=65: .*32",
                "5:3: `65` is not a whole number from 1 to 64",
            ),
            (
                "s channel=1 channel=2: .*32",
                "5:13: the track already has the option `channel`",
            ),
            (
                "s channel=1 echo=3,14: .*32",
                "5:13: a track with the option `channel` cannot have",
            ),
            (
                "i chords=arpeggio channel=1: .*32",
                "5:19: a track with the option `channel` cannot have",
            ),
            (
                "s channel=2: . x .*30\ni channel=2: x D04 .*30",
                "6:16: the track `s` already has a cell in this row on channel 2",
            ),
        ];
        for (tracks, expected) in cases {
            let error = numbered(tracks).unwrap_err();
            assert!(error.starts_with(expected), "{tracks}: {error}");
        }
    }

    #[test]
    fn repeats_a_named_effect() {
        let named = cells("C-3/glide(16) glide(16)*3 [speed(7) speed(5)]*14").unwrap();
        let codes = cells("C-3/G10 G10*3 [A07 A05]*14").unwrap();
        assert_eq!(named, codes);
    }

    #[test]
    fn repeats_nested_groups() {
        let parsed = cells("[[C-3 .]*3 D-3 .]*4").unwrap();
        let expected = [
            play("C-3"),
            Cell::default(),
            play("C-3"),
            Cell::default(),
            play("C-3"),
            Cell::default(),
            play("D-3"),
            Cell::default(),
        ]
        .repeat(4);
        assert_eq!(parsed, expected);
    }

    #[test]
    fn reports_track_errors() {
        let cases = [
            (
                "x...",
                1,
                "the track has 4 rows, but the pattern `p` has 32",
            ),
            ("x... H-3", 9, "unknown cell `H-3`"),
            ("C-3:65", 4, "`65` is not a whole number from 0 to 64"),
            ("C-3/9", 4, "`9` is not an effect"),
            (
                "x... C-3/vibrato(6,16)",
                9,
                "`16` is not a whole number from 1 to 15",
            ),
            ("vibrato(6, 3)", 4, "`vibrato(6,` must end with `)`"),
            ("vibrato", 4, "`vibrato` has the wrong number"),
            ("vibrat(6,3)", 4, "`vibrat(6,3)` is not an effect"),
            ("[x...", 4, "this `[` has no `]`"),
            ("x...]", 8, "this `]` has no `[`"),
            ("x*0", 4, "`0` is not a whole number from 1 to 200"),
            ("[x*200]*200", 10, "there are more than 200 rows"),
            ("*4", 4, "expected a cell before `*`"),
        ];
        for (track, column, reason) in cases {
            let error = cells(track).unwrap_err();
            assert_eq!((error.line, error.column), (4, column), "{track}: {error}");
            assert!(error.reason.starts_with(reason), "{track}: {error}");
        }
    }

    #[test]
    fn reports_declaration_errors() {
        let cases = [
            ("", "1:1: the file has no `song` line"),
            ("song \"T\"", "1:9: the file has no `order` line"),
            ("song T", "1:6: expected text in quotes"),
            ("song \"T", "1:6: the text has no closing quote"),
            ("song \"T\" tempo=20", "1:10: `20` is not a whole number"),
            ("melody", "1:1: unknown declaration `melody`"),
            ("sample a \"a\" loop=9..3", "1:14: the loop must end"),
            (
                "sample a \"a\"\nsample a \"b\"",
                "2:8: the sample `a` already",
            ),
            (
                "sample a \"a\"\ninstrument a a",
                "2:12: the sample `a` already exists",
            ),
            (
                "sample a \"a\"\ninstrument b a\nsample b \"b\"",
                "3:8: the instrument `b` already exists",
            ),
            ("instrument a", "1:1: write `instrument name sample`"),
            ("instrument a b", "1:14: unknown sample `b`"),
            ("pattern p rows=16 {", "1:11: `16` is not a whole number"),
            ("pattern p {", "1:1: the pattern `p` has no end"),
            ("pattern p {\nx...\n}", "2:1: start the track"),
            (
                "pattern p {\nkick: x\n}",
                "2:1: unknown sample or instrument `kick`",
            ),
            ("order p", "1:7: unknown pattern `p`"),
        ];
        for (source, expected) in cases {
            let error = parse(source).unwrap_err().to_string();
            assert!(error.starts_with(expected), "{source:?}: {error}");
        }
    }

    /// Gives the position and the start of the reason of each error.
    fn all_errors(source: &str) -> Vec<String> {
        let errors = super::parse(source).unwrap_err();
        std::iter::once(errors.first)
            .chain(errors.others)
            .map(|error| error.to_string())
            .collect()
    }

    #[track_caller]
    fn assert_errors(source: &str, expected: &[&str]) {
        let errors = all_errors(source);
        let equal = errors.len() == expected.len()
            && errors
                .iter()
                .zip(expected)
                .all(|(e, start)| e.starts_with(start));
        assert!(equal, "{source}\nexpected {expected:#?}\nfound {errors:#?}");
    }

    #[test]
    fn reports_the_errors_of_each_track_and_declaration() {
        let source = concat!(
            "song \"T\" tempo=1\n",
            "sample a \"a\" volume=99\n",
            "sample b \"b\"\n",
            "phrase riff {\n",
            "H-3 H-4\n",
            "H-5\n",
            "}\n",
            "pattern p rows=32 {\n",
            "b: x\n",
            "b: H-1 H-2 .*31\n",
            "   H-3\n",
            "b mode=1: x\n",
            "   H-4\n",
            "b: [x .*31\n",
            "}\n",
            "order p q*0 r",
        );
        assert_errors(
            source,
            &[
                "1:10: `1` is not a whole number from 32",
                "2:14: `99` is not a whole number",
                "5:1: unknown cell `H-3`",
                "9:1: the track has 1 rows",
                "10:4: unknown cell `H-1`",
                "12:3: unknown track option `mode`",
                "14:4: this `[` has no `]`",
                "16:9: `0` is not a whole number",
                "16:13: unknown pattern `r`",
            ],
        );
    }

    #[test]
    fn reports_one_error_for_one_mistake() {
        let track =
            "pattern p rows=32 {\ns: x .*31\n}\npattern q rows=32 {\ns: x .*31\n}\norder p q";
        let song = |declarations: &str| format!("song \"T\"\n{declarations}\n{track}");
        let cases = [
            // A sound with an error.
            (song("sample s \"s\" root=H-3"), "2:14: `H-3` is not a note"),
            (song("sample s \"s"), "2:10: the text has no closing quote"),
            (song("sample s"), "2:1: write `sample name"),
            (song("smaple s \"s\""), "2:1: unknown declaration `smaple`"),
            (
                song("sample a \"a\" pan=x\ninstrument b a\ninstrument s b:..C-4 a:C#4.."),
                "2:14: `x` is not a whole number",
            ),
            (song("instrument s a"), "2:14: unknown sample `a`"),
            (song(""), "4:1: unknown sample or instrument `s`"),
            (
                song("instrument a t\ninstrument s t"),
                "2:14: unknown sample `t`",
            ),
            // A phrase without a declaration.
            (
                song("sample s \"s\"").replace("x .*31", "riff riff+2"),
                "4:4: unknown cell `riff`",
            ),
            // A block with an error in its first line.
            (
                song("sample s \"s\"").replace("p rows=32", "p rows=9"),
                "3:11: `9` is not a whole number",
            ),
            (
                song("sample s \"s\"").replace("p rows=32 {", "p rows=32"),
                "3:11: the `pattern` line must end with `{`",
            ),
            (
                song("sample s \"s\"").replace("pattern p", "patern p"),
                "3:1: unknown declaration `patern`",
            ),
            // A block without an end, or with two ends.
            (
                song("sample s \"s\"").replacen("}\n", "", 1),
                "3:1: the pattern `p` has no end",
            ),
            (
                song("sample s \"s\"").replacen("s: x", "}\ns: x", 1),
                "5:1: unknown declaration `s:`",
            ),
            (
                song("sample s \"s\"").replace("}\norder", "} order"),
                "8:3: a line with `}` must contain nothing else",
            ),
            // A line that must be in the file, but with an error.
            (
                song("sample s \"s\"").replace("song \"T\"", "song T"),
                "1:6: expected text in quotes",
            ),
            (
                song("sample s \"s\"").replace("order p q", "order z"),
                "9:7: unknown pattern `z`",
            ),
            (
                song("sample s \"s\"").replace("order", "oder"),
                "9:1: unknown declaration `oder`",
            ),
            // Tracks without a name.
            (
                song("sample s \"s\"").replacen("s: x .*31", "x .*15\n.*16", 1),
                "4:1: start the track",
            ),
            // A phrase with an error, that a different phrase and a track use.
            (
                song("sample s \"s\"\nphrase a {\nH-3\n}\nphrase b {\na+2\n}")
                    .replace("x .*31", "b-1*2 .*30"),
                "4:1: unknown cell `H-3`",
            ),
            // The name of the phrase is a keyword.
            (
                song("sample s \"s\"\nphrase song {\nH-3\n}")
                    .replace("s: x .*31", "s: x\nsong .*30"),
                "4:1: unknown cell `H-3`",
            ),
            (
                song("sample s \"s\"\nphrase a-2 {\nC-5\n}").replace("x .*31", "a-2 .*31"),
                "3:8: the end of `a-2` is also a transposition",
            ),
        ];
        for (source, expected) in cases {
            assert_errors(&source, &[expected]);
        }
    }

    #[test]
    fn a_mistake_does_not_hide_a_different_mistake() {
        let pattern = |cells: &str| format!("pattern p rows=32 {{\n{cells}\n}}\norder p");
        let unknown_sound = "unknown sample or instrument `s`";
        let cases = [
            // The first cell in a block that modc ignores.
            (
                format!(
                    "song \"T\"\nsample s \"s\"\npatern q {{\ns: riff .*31\n}}\n{}",
                    pattern("s: riff .*31")
                ),
                vec![
                    "3:1: unknown declaration `patern`".to_string(),
                    "7:4: unknown cell `riff`".to_string(),
                ],
            ),
            // The words of a `song` or an `order` line are not names of sounds.
            (
                format!("song s\n{}", pattern("s: x .*31")),
                vec![
                    "1:6: expected text in quotes".to_string(),
                    format!("3:1: {unknown_sound}"),
                ],
            ),
            // The sample is correct, but its range is not.
            (
                format!(
                    "song \"T\"\nsample riff \"s\"\ninstrument i riff:C-5..C-3\n{}",
                    pattern("riff: riff .*31")
                ),
                vec![
                    "3:14: the range must start".to_string(),
                    "5:7: unknown cell `riff`".to_string(),
                ],
            ),
            // These cells are not the names of phrases.
            (
                format!(
                    "song \"T\"\nsample s \"s\"\n{}",
                    pattern("s: x..z\ns: x..z")
                ),
                vec![
                    "4:4: unknown cell `x..z`".to_string(),
                    "5:4: unknown cell `x..z`".to_string(),
                ],
            ),
        ];
        for (source, expected) in cases {
            let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
            assert_errors(&source, &expected);
        }
    }

    #[test]
    fn reports_a_missing_line_at_the_end_of_the_file() {
        assert_errors(
            "sample a \"a.wav\" pan=99",
            &[
                "1:18: `99` is not a whole number",
                "1:24: the file has no `song` line",
                "1:24: the file has no `order` line",
            ],
        );
    }

    #[test]
    fn examines_the_cells_of_a_track_with_an_unknown_sound() {
        let song = "song \"T\"\npattern p rows=32 {\ns: x C-5maj == .*29\ns: H-3\ns: x\n}\norder p";
        assert_errors(
            song,
            &[
                "3:1: unknown sample or instrument `s`",
                "4:4: unknown cell `H-3`",
                "5:1: the track has 1 rows",
            ],
        );
    }

    #[test]
    fn keywords_can_be_names_in_a_pattern() {
        let song = "song \"T\"\nsample order \"s\"\nphrase song {\nC-5\n}\npattern p rows=32 {\norder: x\nsong song .*29\norder echo=1,9: x .*31\n}\norder p";
        assert_eq!(parse(song).unwrap().patterns[0].tracks.len(), 3);
    }
}
