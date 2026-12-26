//! The parser from source text to a [`Song`].

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use crate::chord::Chord;
use crate::effect::Effect;
use crate::song::{
    Cell, Envelope, Event, Instrument, Level, Loop, NewNote, Note, Pattern, Point, Sample, Song,
    Source, Span, Tone, Track, Zone, MAX_ROWS, MIN_ROWS,
};

const DEFAULT_ROWS: usize = 64;
const DEFAULT_TEMPO: u8 = 125;
const DEFAULT_SPEED: u8 = 6;
const MAX_ORDER: usize = 255;
/// The fastest fade-out. A released note is silent after 4 ticks.
const DEFAULT_FADE: u16 = 256;
const INSTRUMENT_USAGE: &str = "write `instrument name sample`, with the name of a sample";
const MAX_POINTS: usize = 25;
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

#[derive(Debug, Clone, Copy)]
struct Position {
    line: usize,
    column: usize,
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

/// One row of a track in the source text. A cell with a chord plays its root note.
#[derive(Debug, Clone, Default)]
struct Step {
    cell: Cell,
    chord: Option<Chord>,
}

impl From<Cell> for Step {
    fn from(cell: Cell) -> Step {
        Step { cell, chord: None }
    }
}

struct OpenTrack {
    source: Source,
    at: Position,
    /// `None` if the track does not permit chords.
    chords: Option<ChordMode>,
    /// The event for a channel that has no note in the subsequent chord.
    stop: Event,
    steps: Vec<Step>,
    /// The brackets that are open, with the index of the first cell in each.
    groups: Vec<(Position, usize)>,
}

struct OpenPattern {
    at: Position,
    name: String,
    rows: usize,
    tracks: Vec<OpenTrack>,
    current: Option<OpenTrack>,
}

#[derive(Default)]
struct Parser {
    header: Option<(String, u8, u8)>,
    samples: Vec<Sample>,
    instruments: Vec<Instrument>,
    patterns: Vec<OpenPattern>,
    order: Vec<usize>,
    open: Option<OpenPattern>,
}

/// Parses the source text of a song.
pub fn parse(source: &str) -> Result<Song, Error> {
    let mut parser = Parser::default();
    for (index, line) in source.lines().enumerate() {
        let words = split_words(line, index + 1)?;
        let Some((first, rest)) = words.split_first() else {
            continue;
        };
        match parser.open.take() {
            Some(open) => parser.pattern_line(open, *first, rest)?,
            None => parser.declaration(*first, rest)?,
        }
    }
    parser.finish(Position {
        line: source.lines().count().max(1),
        column: 1,
    })
}

impl Parser {
    fn declaration(&mut self, keyword: Word, rest: &[Word]) -> Result<(), Error> {
        match keyword.text {
            "song" => self.song(keyword, rest),
            "sample" => self.sample(keyword, rest),
            "instrument" => self.instrument(keyword, rest),
            "pattern" => self.pattern(keyword, rest),
            "order" => self.order(keyword, rest),
            other => Err(keyword.error(format!(
                "unknown declaration `{other}`. Use `song`, `sample`, `instrument`, `pattern` or `order`"
            ))),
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
        let mut zones: Vec<Zone> = Vec::new();
        for word in samples {
            let zone = self.zone(*word, samples.len() == 1)?;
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
            volume_swing: 0,
            pan_swing: Level::MIN,
            cutoff: None,
            resonance: None,
        };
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
                ("volume-swing", value) => instrument.volume_swing = word.number(value, 0, 100)?,
                ("pan-swing", value) => instrument.pan_swing = word.level(value)?,
                ("cutoff", value) => instrument.cutoff = Some(word.number(value, 0, 127)?),
                ("resonance", value) => instrument.resonance = Some(word.number(value, 0, 127)?),
                (other, _) => {
                    return Err(word.error(format!(
                        "unknown instrument option `{other}`. Use `volume`, `volume-envelope`, `pan-envelope`, `pitch-envelope`, `filter-envelope`, `fade`, `new-note`, `volume-swing`, `pan-swing`, `cutoff` or `resonance`"
                    )))
                }
            }
        }
        self.instruments.push(instrument);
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
        self.open = Some(OpenPattern {
            at: keyword.at,
            name: name.text.to_string(),
            rows,
            tracks: Vec::new(),
            current: None,
        });
        Ok(())
    }

    fn pattern_line(
        &mut self,
        mut open: OpenPattern,
        first: Word,
        rest: &[Word],
    ) -> Result<(), Error> {
        if first.text == "}" {
            if let Some(extra) = rest.first() {
                return Err(extra.error("a line with `}` must contain nothing else"));
            }
            open.close_track()?;
            self.patterns.push(open);
            return Ok(());
        }

        let (header, cells) = split_header(first, rest)?;
        if let Some((name, chords)) = header {
            open.close_track()?;
            let source = self.find_source(first, name)?;
            open.current = Some(OpenTrack {
                source,
                at: first.at,
                chords,
                stop: self.stop_event(source),
                steps: Vec::new(),
                groups: Vec::new(),
            });
        }
        let Some(track) = open.current.as_mut() else {
            return Err(first.error(
                "start the track with the name of a sample or an instrument: `kick: x...`",
            ));
        };
        let sound = match track.source {
            Source::Sample(index) => Sound::Sample(&self.samples[index]),
            Source::Instrument(index) => {
                let instrument = &self.instruments[index];
                match instrument.zones[..] {
                    [zone] => Sound::Instrument(instrument, Some(&self.samples[zone.sample])),
                    _ => Sound::Instrument(instrument, None),
                }
            }
        };
        if header.is_none() {
            track.add(first, sound)?;
        }
        for word in cells {
            track.add(*word, sound)?;
        }
        self.open = Some(open);
        Ok(())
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
            let (name, count) = word.repeat(MAX_ORDER)?;
            let index = self
                .patterns
                .iter()
                .position(|pattern| pattern.name == name)
                .ok_or_else(|| {
                    word.error(format!(
                        "unknown pattern `{name}`. Declare it before the `order` line"
                    ))
                })?;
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

    fn find_source(&self, word: Word, name: &str) -> Result<Source, Error> {
        self.source(name).ok_or_else(|| {
            word.error(format!(
                "unknown sample or instrument `{name}`. Declare it before the pattern"
            ))
        })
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

    fn finish(self, end: Position) -> Result<Song, Error> {
        if let Some(open) = self.open {
            return Err(open.at.error(format!(
                "the pattern `{}` has no end. Add a line with `}}`",
                open.name
            )));
        }
        let Some((title, tempo, speed)) = self.header else {
            return Err(end.error("the file has no `song` line. Add `song \"Title\"`"));
        };
        if self.order.is_empty() {
            return Err(end.error("the file has no `order` line. Add `order` and pattern names"));
        }
        Ok(Song {
            title,
            tempo,
            speed,
            samples: self.samples,
            instruments: self.instruments,
            patterns: divide_tracks(self.patterns),
            order: self.order,
        })
    }
}

impl OpenPattern {
    fn close_track(&mut self) -> Result<(), Error> {
        let Some(track) = self.current.take() else {
            return Ok(());
        };
        if let Some((at, _)) = track.groups.last() {
            return Err(at.error("this `[` has no `]`"));
        }
        if track.steps.len() != self.rows {
            return Err(track.at.error(format!(
                "the track has {} rows, but the pattern `{}` has {}",
                track.steps.len(),
                self.name,
                self.rows
            )));
        }
        self.tracks.push(track);
        Ok(())
    }
}

impl OpenTrack {
    fn add(&mut self, word: Word, sound: Sound) -> Result<(), Error> {
        if word.text == "|" {
            return Ok(());
        }
        if word.text == "[" {
            self.groups.push((word.at, self.steps.len()));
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
            let start = self.steps.len();
            let steps = parse_steps(word, text, sound)?;
            for step in &steps {
                if let Some(event) = step.cell.event {
                    check_event(word, event, sound)?;
                }
                if let Some(chord) = &step.chord {
                    self.check_chord(word, chord, step.cell, sound)?;
                }
            }
            self.steps.extend(steps);
            start
        };

        let length = self.steps.len() - start;
        if start + length * count > MAX_ROWS {
            return Err(word.error(format!(
                "the track has more than {MAX_ROWS} rows. Divide it into more patterns"
            )));
        }
        for _ in 1..count {
            self.steps.extend_from_within(start..start + length);
        }
        Ok(())
    }

    fn check_chord(
        &self,
        word: Word,
        chord: &Chord,
        cell: Cell,
        sound: Sound,
    ) -> Result<(), Error> {
        match self.chords {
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
}

/// The name of a track and its `chords` option.
type Header<'a> = (&'a str, Option<ChordMode>);

/// Divides a line into the header of a track and its cells. If the line continues a track, it
/// has no header, and `first` is a cell.
fn split_header<'a, 'b>(
    first: Word<'a>,
    rest: &'b [Word<'a>],
) -> Result<(Option<Header<'a>>, &'b [Word<'a>]), Error> {
    if let Some(name) = first.text.strip_suffix(':') {
        if let Some(option) = rest.first().filter(|word| word.text.starts_with("chords=")) {
            return Err(option.error(format!(
                "write the option before the colon: `{name} {}:`",
                option.text.trim_end_matches(':')
            )));
        }
        return Ok((Some((name, None)), rest));
    }
    let Some((word, cells)) = rest.split_first() else {
        return Ok((None, rest));
    };
    // The cell `==` has no text before its first `=`.
    let (option, value) = match word.text.split_once('=') {
        Some((option, value)) if !option.is_empty() => (option, value),
        _ => return Ok((None, rest)),
    };
    if option != "chords" {
        return Err(word.error(format!("unknown track option `{option}`. Use `chords`")));
    }
    let value = value.strip_suffix(':').ok_or_else(|| {
        word.error("write a colon after the option: `lead chords=channels: C-5maj`")
    })?;
    let mode = match value {
        "arpeggio" => ChordMode::Arpeggio,
        "channels" => ChordMode::Channels,
        other => {
            return Err(word.error(format!(
                "`{other}` is not a way to play chords. Use `arpeggio` or `channels`"
            )))
        }
    };
    Ok((Some((first.text, Some(mode))), cells))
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
fn divide_tracks(patterns: Vec<OpenPattern>) -> Vec<Pattern> {
    let channels = |source: Source, copy: usize| {
        patterns
            .iter()
            .filter_map(|pattern| {
                pattern
                    .tracks
                    .iter()
                    .filter(|t| t.source == source)
                    .nth(copy)
            })
            .filter(|track| track.chords == Some(ChordMode::Channels))
            .flat_map(|track| &track.steps)
            .filter_map(|step| step.chord.as_ref())
            .map(|chord| chord.notes().len())
            .max()
            .unwrap_or(1)
    };
    patterns
        .iter()
        .map(|pattern| {
            let mut tracks = Vec::new();
            for (index, track) in pattern.tracks.iter().enumerate() {
                let source = track.source;
                let earlier = &pattern.tracks[..index];
                let copy = earlier.iter().filter(|t| t.source == source).count();
                let cells = match track.chords {
                    Some(ChordMode::Channels) => {
                        divide_chords(&track.steps, track.stop, channels(source, copy))
                    }
                    Some(ChordMode::Arpeggio) => vec![play_arpeggios(&track.steps)],
                    None => vec![track.steps.iter().map(|step| step.cell).collect()],
                };
                tracks.extend(cells.into_iter().map(|cells| Track { source, cells }));
            }
            Pattern {
                name: pattern.name.clone(),
                rows: pattern.rows,
                tracks,
            }
        })
        .collect()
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
    /// The sample is `None` if the instrument has more than one.
    Instrument(&'a Instrument, Option<&'a Sample>),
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

/// Parses one word of a track. A word such as `x..o` has one cell for each character.
fn parse_steps(word: Word, text: &str, sound: Sound) -> Result<Vec<Step>, Error> {
    let sample = match sound {
        Sound::Sample(sample) => Some(sample),
        Sound::Instrument(_, sample) => sample,
    };
    let event = text.split([':', '/']).next().unwrap_or_default();
    if sample.is_none() && event.contains(['x', 'o']) && event.chars().all(|c| "xo.".contains(c)) {
        return Err(word.error(
            "`x` and `o` play the root note of a sample, but this instrument has more than one sample. Write a note: `C-3`",
        ));
    }
    let steps: Option<Vec<Step>> = text
        .chars()
        .map(|step| parse_step(step, sample).map(Step::from))
        .collect();
    match steps {
        Some(steps) if !steps.is_empty() => Ok(steps),
        _ => Ok(vec![parse_cell(word, text, sample)?]),
    }
}

/// `sample` gives the root note and the volume of a hit.
fn parse_step(step: char, sample: Option<&Sample>) -> Option<Cell> {
    match step {
        '.' => Some(Cell::default()),
        'x' => Some(Cell {
            event: Some(Event::Play(sample?.root)),
            ..Cell::default()
        }),
        'o' => Some(Cell {
            event: Some(Event::Play(sample?.root)),
            volume: Some(sample?.volume.half()),
            effect: None,
        }),
        _ => None,
    }
}

/// Parses `event:volume/effect`. Each part is optional, but one part must be there.
fn parse_cell(word: Word, text: &str, sample: Option<&Sample>) -> Result<Step, Error> {
    let named = !text.contains('/') && Effect::is_named(text);
    if named || Effect::parse(text).is_some() {
        return Ok(Cell {
            effect: Some(parse_effect(word, text)?),
            ..Cell::default()
        }
        .into());
    }

    let (text, effect) = match text.split_once('/') {
        Some((text, effect)) => (text, Some(parse_effect(word, effect)?)),
        None => (text, None),
    };
    let (event, volume) = match text.split_once(':') {
        Some((event, volume)) => (event, Some(word.level(volume)?)),
        None => (text, None),
    };
    let chord = parse_chord(word, event)?;
    let note = match &chord {
        Some(chord) => Some(chord.root()),
        None => Note::parse(event),
    };
    let base = match event {
        "" if volume.is_none() && effect.is_none() => {
            return Err(word.error("expected a cell before `*`"))
        }
        "" => Cell::default(),
        "^^" => Cell {
            event: Some(Event::Cut),
            ..Cell::default()
        },
        "==" => Cell {
            event: Some(Event::Release),
            ..Cell::default()
        },
        "x" | "o" | "." => event
            .chars()
            .next()
            .and_then(|step| parse_step(step, sample))
            .unwrap_or_default(),
        _ => Cell {
            event: Some(Event::Play(note.ok_or_else(|| {
                word.error(format!(
                    "unknown cell `{event}`. Use a note (`C-5`), a chord (`C-5maj`), `x`, `o`, `^^`, `==`, `.` or an effect (`A02` or `speed(2)`)"
                ))
            })?)),
            ..Cell::default()
        },
    };
    Ok(Step {
        cell: Cell {
            event: base.event,
            volume: volume.or(base.volume),
            effect,
        },
        chord,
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

fn check_name(word: Word) -> Result<(), Error> {
    let valid = word
        .text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if valid {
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
fn split_words(line: &str, number: usize) -> Result<Vec<Word<'_>>, Error> {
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
            return Ok(words);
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
    if let Some(from) = start {
        if quoted {
            return Err(word(from, line.len()).error("the text has no closing quote"));
        }
        words.push(word(from, line.len()));
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            instrument("volume=20 volume-envelope=0:0,6:64:sustain,90:0 pan-envelope=0:-32:loop,20:32:loop:sustain,40:0:sustain filter-envelope=0:64,9999:8 fade=32 new-note=release volume-swing=15 pan-swing=8 cutoff=90 resonance=40"),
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
                "5:3: write a colon after the option",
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
            ("[x*200]*200", 10, "the track has more than 200 rows"),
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
            ("song \"T\"", "1:1: the file has no `order` line"),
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
            ("pattern p {\nx...", "2:1: start the track"),
            (
                "pattern p {\nkick: x",
                "2:1: unknown sample or instrument `kick`",
            ),
            ("order p", "1:7: unknown pattern `p`"),
        ];
        for (source, expected) in cases {
            let error = parse(source).unwrap_err().to_string();
            assert!(error.starts_with(expected), "{source:?}: {error}");
        }
    }
}
