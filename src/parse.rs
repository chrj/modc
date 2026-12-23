//! The parser from source text to a [`Song`].

use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use crate::song::{
    Cell, Effect, Event, Level, Loop, Note, Pattern, Sample, Song, Track, MAX_ROWS, MIN_ROWS,
};

const DEFAULT_ROWS: usize = 64;
const DEFAULT_TEMPO: u8 = 125;
const DEFAULT_SPEED: u8 = 6;
const MAX_ORDER: usize = 255;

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

struct OpenTrack {
    sample: usize,
    at: Position,
    cells: Vec<Cell>,
    /// The brackets that are open, with the index of the first cell in each.
    groups: Vec<(Position, usize)>,
}

struct OpenPattern {
    at: Position,
    name: String,
    rows: usize,
    tracks: Vec<Track>,
    current: Option<OpenTrack>,
}

#[derive(Default)]
struct Parser {
    header: Option<(String, u8, u8)>,
    samples: Vec<Sample>,
    patterns: Vec<Pattern>,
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
            "pattern" => self.pattern(keyword, rest),
            "order" => self.order(keyword, rest),
            other => Err(keyword.error(format!(
                "unknown declaration `{other}`. Use `song`, `sample`, `pattern` or `order`"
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
        check_name(*name)?;
        if self.samples.iter().any(|sample| sample.name == name.text) {
            return Err(name.error(format!("the sample `{}` already exists", name.text)));
        }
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
            self.patterns.push(Pattern {
                name: open.name,
                rows: open.rows,
                tracks: open.tracks,
            });
            return Ok(());
        }

        let continued = match first.text.strip_suffix(':') {
            Some(name) => {
                open.close_track()?;
                open.current = Some(OpenTrack {
                    sample: self.find_sample(first, name)?,
                    at: first.at,
                    cells: Vec::new(),
                    groups: Vec::new(),
                });
                None
            }
            None => Some(first),
        };
        let Some(track) = open.current.as_mut() else {
            return Err(first.error("start the track with the name of a sample: `kick: x...`"));
        };
        let sample = &self.samples[track.sample];
        for word in continued.iter().chain(rest) {
            track.add(*word, sample)?;
        }
        self.open = Some(open);
        Ok(())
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

    fn find_sample(&self, word: Word, name: &str) -> Result<usize, Error> {
        self.samples
            .iter()
            .position(|sample| sample.name == name)
            .ok_or_else(|| {
                word.error(format!(
                    "unknown sample `{name}`. Declare it before the pattern"
                ))
            })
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
            patterns: self.patterns,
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
        if track.cells.len() != self.rows {
            return Err(track.at.error(format!(
                "the track has {} rows, but the pattern `{}` has {}",
                track.cells.len(),
                self.name,
                self.rows
            )));
        }
        self.tracks.push(Track {
            sample: track.sample,
            cells: track.cells,
        });
        Ok(())
    }
}

impl OpenTrack {
    fn add(&mut self, word: Word, sample: &Sample) -> Result<(), Error> {
        if word.text == "|" {
            return Ok(());
        }
        if word.text == "[" {
            self.groups.push((word.at, self.cells.len()));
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
            let start = self.cells.len();
            self.cells.extend(parse_cells(word, text, sample)?);
            start
        };

        let length = self.cells.len() - start;
        if start + length * count > MAX_ROWS {
            return Err(word.error(format!(
                "the track has more than {MAX_ROWS} rows. Divide it into more patterns"
            )));
        }
        for _ in 1..count {
            self.cells.extend_from_within(start..start + length);
        }
        Ok(())
    }
}

/// Parses one word of a track. A word such as `x..o` has one cell for each character.
fn parse_cells(word: Word, text: &str, sample: &Sample) -> Result<Vec<Cell>, Error> {
    let steps: Option<Vec<Cell>> = text.chars().map(|step| parse_step(step, sample)).collect();
    match steps {
        Some(cells) if !cells.is_empty() => Ok(cells),
        _ => Ok(vec![parse_cell(word, text, sample)?]),
    }
}

fn parse_step(step: char, sample: &Sample) -> Option<Cell> {
    let hit = Cell {
        event: Some(Event::Play(sample.root)),
        ..Cell::default()
    };
    match step {
        '.' => Some(Cell::default()),
        'x' => Some(hit),
        'o' => Some(Cell {
            volume: Some(sample.volume.half()),
            ..hit
        }),
        _ => None,
    }
}

/// Parses `event:volume/effect`. Each part is optional, but one part must be there.
fn parse_cell(word: Word, text: &str, sample: &Sample) -> Result<Cell, Error> {
    if let Some(effect) = Effect::parse(text) {
        return Ok(Cell {
            effect: Some(effect),
            ..Cell::default()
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
    let base = match event {
        "" if volume.is_none() && effect.is_none() => {
            return Err(word.error("expected a cell before `*`"))
        }
        "" => Cell::default(),
        "^^" => Cell {
            event: Some(Event::Cut),
            ..Cell::default()
        },
        "x" | "o" | "." => event
            .chars()
            .next()
            .and_then(|step| parse_step(step, sample))
            .unwrap_or_default(),
        _ => Cell {
            event: Some(Event::Play(Note::parse(event).ok_or_else(|| {
                word.error(format!(
                    "unknown cell `{event}`. Use a note (`C-5`), `x`, `o`, `^^`, `.` or an effect (`A02`)"
                ))
            })?)),
            ..Cell::default()
        },
    };
    Ok(Cell {
        event: base.event,
        volume: volume.or(base.volume),
        effect,
    })
}

fn parse_effect(word: Word, text: &str) -> Result<Effect, Error> {
    Effect::parse(text).ok_or_else(|| {
        word.error(format!(
            "`{text}` is not an effect. Write a letter and two hexadecimal digits: `A02`"
        ))
    })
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
            ("pattern p rows=16 {", "1:11: `16` is not a whole number"),
            ("pattern p {", "1:1: the pattern `p` has no end"),
            ("pattern p {\nx...", "2:1: start the track"),
            ("pattern p {\nkick: x", "2:1: unknown sample `kick`"),
            ("order p", "1:7: unknown pattern `p`"),
        ];
        for (source, expected) in cases {
            let error = parse(source).unwrap_err().to_string();
            assert!(error.starts_with(expected), "{source:?}: {error}");
        }
    }
}
