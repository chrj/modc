//! Converts the samples and the instruments of a module.

use std::path::{Path, PathBuf};

use super::cells::ChannelCell;
use super::read::{self, Key, Module};
use super::Problems;
use crate::parse::{DEFAULT_FADE, MAX_POINTS};
use crate::song::{
    DuplicateAction, DuplicateCheck, Duplicates, Envelope, Event, Instrument, Level, Loop, NewNote,
    Note, Point, Sample, Source, Span, Tone, Zone,
};
use crate::wav::Audio;

const MAX_NAME: usize = 20;
const NOTES: u8 = Note::MAX.number() + 1;
/// The last point of an envelope can move to a later tick, so this is less than the limit.
const LAST_TICK: u16 = 9900;
/// The effect `Z` and the effects `S70` to `S7C` have no result in a song without instruments.
const FILTER: u8 = b'Z' - b'A' + 1;
const SPECIAL: u8 = b'S' - b'A' + 1;

/// The result of a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// `volume` is the volume of the sample.
    Plays { volume: Level },
    /// The sample is not in the module, so the note stops the previous note.
    Silence,
    /// The player ignores the note.
    Nothing,
}

/// The samples and the instruments of the song.
pub struct Sounds {
    pub samples: Vec<Sample>,
    /// The audio of each sample.
    pub audio: Vec<Audio>,
    pub instruments: Vec<Instrument>,
    /// The sound for each number in a pattern. The first number is 1. The value is `None` if the
    /// number has no audio.
    sources: Vec<Option<Source>>,
    has_instruments: bool,
}

impl Sounds {
    pub fn source(&self, number: u8) -> Option<Source> {
        let index = usize::from(number).checked_sub(1)?;
        *self.sources.get(index)?
    }

    /// The instrument with a number, if it is not a plain sample.
    pub fn instrument(&self, number: u8) -> Option<&Instrument> {
        match self.source(number)? {
            Source::Instrument(index) => self.instruments.get(index),
            Source::Sample(_) => None,
        }
    }

    /// The first sound of the song.
    pub fn first(&self) -> Option<Source> {
        self.sources.iter().flatten().next().copied()
    }

    /// Tells if the note of a cell sets the pan.
    pub fn has_pan(&self, cell: &ChannelCell) -> bool {
        match (cell.sound, cell.cell.event) {
            (Some(number), Some(Event::Play(note))) => self.is_panned(number, note),
            _ => false,
        }
    }

    /// Tells if the sample of a note has a pan.
    pub fn is_panned(&self, number: u8, note: Note) -> bool {
        let sample = self.sample(number, note);
        sample.is_some_and(|index| self.samples[index].pan.is_some())
    }

    /// Tells if two notes have the same audio, but different samples in the song.
    pub fn is_other_variant(&self, first: (u8, Note), second: (u8, Note)) -> bool {
        let first = self.sample(first.0, first.1);
        let second = self.sample(second.0, second.1);
        first.zip(second).is_some_and(|(first, second)| {
            first != second && self.samples[first].path == self.samples[second].path
        })
    }

    pub fn sound(&self, number: u8, note: Note) -> Sound {
        match self.sample(number, note) {
            Some(index) => Sound::Plays {
                volume: self.samples[index].volume,
            },
            None if self.has_instruments => Sound::Nothing,
            None => Sound::Silence,
        }
    }

    /// The index of the sample that plays a note.
    fn sample(&self, number: u8, note: Note) -> Option<usize> {
        match self.source(number) {
            Some(Source::Sample(index)) => Some(index),
            Some(Source::Instrument(index)) => self.instruments[index]
                .zones
                .iter()
                .find(|zone| zone.contains(note))
                .map(|zone| zone.sample),
            None => None,
        }
    }
}

/// A sample with the settings that an instrument can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Variant {
    /// The index in the module.
    sample: usize,
    /// The number of semitones between the note and the pitch.
    shift: i32,
    pan: Option<u8>,
}

/// The converted audio of a sample.
struct File {
    /// The index in the module.
    sample: usize,
    path: PathBuf,
    audio: Audio,
    looping: Loop,
}

/// A range of notes with the same variant.
#[derive(Debug, Clone, Copy)]
struct Range {
    variant: Variant,
    low: u8,
    high: u8,
}

/// Converts the sounds. `directory` is the directory of the sample files in the source text.
pub fn convert(module: &Module, directory: &Path, problems: &mut Problems) -> Sounds {
    let own = |index: usize| Variant {
        sample: index,
        shift: 0,
        pan: module.samples[index].pan,
    };
    let ranges: Vec<Vec<Range>> = if module.has_instruments {
        let instruments = module.instruments.iter().enumerate();
        instruments
            .map(|(index, instrument)| {
                let notes = used_notes(module, index as u8 + 1);
                ranges(module, instrument, &notes, problems)
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut variants: Vec<Variant> = ranges.iter().flatten().map(|range| range.variant).collect();
    let has_audio = |index: &usize| !module.samples[*index].frames.is_empty();
    for index in (0..module.samples.len()).filter(has_audio) {
        if !variants.iter().any(|variant| variant.sample == index) {
            variants.push(own(index));
        }
    }
    variants.sort();
    variants.dedup();
    // The variant with the settings of the module is the first.
    variants.sort_by_key(|variant| (variant.sample, *variant != own(variant.sample)));

    let find = |variant: &Variant| variants.iter().position(|other| other == variant);
    let converted: Vec<Instrument> = ranges
        .iter()
        .zip(&module.instruments)
        .map(|(ranges, instrument)| {
            let zones = ranges.iter().filter_map(|range| {
                Some(Zone {
                    sample: find(&range.variant)?,
                    low: Note::new(range.low)?,
                    high: Note::new(range.high)?,
                })
            });
            convert_instrument(instrument, zones.collect(), problems)
        })
        .collect();
    // A song without instruments has no filter and no actions for new notes.
    let needs_instruments = converted.iter().all(is_plain)
        && module
            .patterns
            .iter()
            .flat_map(|p| p.rows.iter().flatten())
            .any(|cell| matches!(cell.effect, Some((FILTER, _) | (SPECIAL, 0x70..=0x7F))));

    let mut names = Vec::new();
    let mut instruments = Vec::new();
    let sources = if module.has_instruments {
        converted
            .into_iter()
            .zip(1..)
            .map(|(mut instrument, number)| {
                let first = instrument.zones.first()?.sample;
                if is_plain(&instrument) && !needs_instruments {
                    return Some(Source::Sample(first));
                }
                instrument.name = unique_name(&mut names, &instrument.name, "instrument", number);
                instruments.push(instrument);
                Some(Source::Instrument(instruments.len() - 1))
            })
            .collect()
    } else {
        (0..module.samples.len())
            .map(|index| find(&own(index)).map(Source::Sample))
            .collect()
    };

    let mut samples = Vec::new();
    let mut audio = Vec::new();
    let mut current: Option<File> = None;
    for variant in &variants {
        let sample = &module.samples[variant.sample];
        let number = variant.sample + 1;
        let name = unique_name(&mut names, &sample.name, "sample", number);
        // The variants of a sample use the same file.
        let file = current
            .take()
            .filter(|file| file.sample == variant.sample)
            .unwrap_or_else(|| {
                let (audio, looping) = convert_audio(sample, number, problems);
                File {
                    sample: variant.sample,
                    path: directory.join(format!("{number:02}-{name}.wav")),
                    audio,
                    looping,
                }
            });
        audio.push(file.audio.clone());
        samples.push(Sample {
            name,
            path: file.path.clone(),
            volume: level(sample.volume),
            pan: variant.pan.map(level),
            looping: file.looping,
            root: Note::C5.transpose(-variant.shift).unwrap_or(Note::C5),
        });
        current = Some(file);
    }
    Sounds {
        samples,
        audio,
        instruments,
        sources,
        has_instruments: module.has_instruments,
    }
}

fn level(value: u8) -> Level {
    Level::new(value).unwrap_or(Level::MAX)
}

/// Makes a name from the text of the module. A sound with the same name gets a number.
fn unique_name(names: &mut Vec<String>, text: &str, kind: &str, number: usize) -> String {
    let words = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let mut base: String = words.join("-").chars().take(MAX_NAME).collect();
    base.truncate(base.trim_end_matches('-').len());
    if base.is_empty() {
        base = format!("{kind}{number}");
    }
    let mut name = base.clone();
    let mut copy = 2;
    while names.contains(&name) {
        name = format!("{base}-{copy}");
        copy += 1;
    }
    names.push(name.clone());
    name
}

/// The notes that an instrument can play in the patterns.
fn used_notes(module: &Module, number: u8) -> Vec<u8> {
    let cells = || module.patterns.iter().flat_map(|p| p.rows.iter().flatten());
    // A cell with only a number plays the note of a previous cell.
    let is_alone = cells().any(|cell| cell.note.is_none() && cell.instrument == Some(number));
    let mut notes: Vec<u8> = cells()
        .filter(|cell| is_alone || cell.instrument.is_none_or(|other| other == number))
        .filter_map(|cell| cell.note)
        .filter(|&note| note < NOTES)
        .collect();
    notes.sort_unstable();
    notes.dedup();
    notes
}

/// The sample of each range of notes.
///
/// A table can move each note by a different distance, and the song then needs many samples. In
/// this case, the result contains only the notes of the song.
fn ranges(
    module: &Module,
    instrument: &read::Instrument,
    notes: &[u8],
    problems: &mut Problems,
) -> Vec<Range> {
    let variant = |note: u8, key: &Key| {
        let sample = usize::from(key.sample).checked_sub(1)?;
        let source = module.samples.get(sample)?;
        let shift = i32::from(key.note) - i32::from(note);
        let is_correct = key.note < NOTES && !source.frames.is_empty();
        (is_correct && Note::C5.transpose(-shift).is_some()).then_some(Variant {
            sample,
            shift,
            pan: source.pan.or(instrument.pan),
        })
    };
    let find = |notes: &mut dyn Iterator<Item = u8>| {
        let mut ranges: Vec<Range> = Vec::new();
        let mut is_open = false;
        for note in notes {
            let key = instrument.keys.get(usize::from(note));
            let Some(variant) = key.and_then(|key| variant(note, key)) else {
                is_open = false;
                continue;
            };
            match ranges.last_mut() {
                Some(last) if is_open && last.variant == variant => last.high = note,
                _ => ranges.push(Range {
                    variant,
                    low: note,
                    high: note,
                }),
            }
            is_open = true;
        }
        ranges
    };
    let count = |ranges: &[Range]| {
        let mut variants: Vec<Variant> = ranges.iter().map(|range| range.variant).collect();
        variants.sort();
        variants.dedup();
        variants.len()
    };
    let all = find(&mut (0..NOTES));
    let used = find(&mut notes.iter().copied());
    if count(&all) <= count(&used).max(module.samples.len()) {
        return all;
    }
    if used.is_empty() {
        return all.into_iter().take(1).collect();
    }
    problems.add(
        "the instrument has a different pitch for each note. The text contains only the notes that the song uses",
        &format!("instrument `{}`", instrument.name),
    );
    used
}

/// Tells if an instrument has the same sound as its sample.
fn is_plain(instrument: &Instrument) -> bool {
    let [zone] = instrument.zones[..] else {
        return false;
    };
    let plain = Instrument {
        name: instrument.name.clone(),
        zones: vec![Zone::full(zone.sample)],
        volume: Level::MAX,
        volume_envelope: None,
        pan_envelope: None,
        tone: None,
        fade: 0,
        new_note: NewNote::Cut,
        duplicate_check: None,
        volume_swing: 0,
        pan_swing: Level::MIN,
        cutoff: None,
        resonance: None,
    };
    *instrument == plain
}

fn convert_instrument(
    instrument: &read::Instrument,
    zones: Vec<Zone>,
    problems: &mut Problems,
) -> Instrument {
    let place = format!("instrument `{}`", instrument.name);
    let mut report = |is_found: bool, reason: &str| {
        if is_found {
            problems.add(reason, &place);
        }
    };
    report(
        !instrument.global_volume.is_multiple_of(2),
        "the volume of an instrument has only half of the steps, so the text rounds it down",
    );
    report(
        instrument.fade > DEFAULT_FADE,
        "the fade-out is faster than `fade=256`. The text has `fade=256`",
    );
    report(
        instrument.pitch_pan != 0,
        "the language has no change of the pan with the pitch",
    );
    report(
        instrument.midi_channel != 0,
        "the instrument plays on a MIDI device or a plug-in. The text contains only its sample",
    );
    let envelopes = [
        &instrument.volume_envelope,
        &instrument.pan_envelope,
        &instrument.tone_envelope,
    ];
    report(
        envelopes
            .iter()
            .any(|envelope| envelope.is_on && envelope.is_carried),
        "the language has no envelope that continues at its position when a new note starts",
    );
    let mut envelope = |raw: &read::Envelope, min: i8, max: i8, shift: i8| {
        let (converted, reasons) = convert_envelope(raw, min, max, shift)?;
        for reason in reasons {
            problems.add(reason, &place);
        }
        Some(converted)
    };
    let volume_envelope = envelope(&instrument.volume_envelope, 0, 64, 0);
    let pan_envelope = envelope(&instrument.pan_envelope, -32, 32, 0);
    let tone = if instrument.tone_envelope.is_filter {
        // The file contains -32 to 32 for the levels 0 to 64.
        envelope(&instrument.tone_envelope, 0, 64, 32).map(Tone::Filter)
    } else {
        envelope(&instrument.tone_envelope, -32, 32, 0).map(Tone::Pitch)
    };
    let duplicates = match instrument.duplicate_check {
        1 => Some(Duplicates::Note),
        2 => Some(Duplicates::Sample),
        3 => Some(Duplicates::Instrument),
        _ => None,
    };
    Instrument {
        name: instrument.name.clone(),
        zones,
        volume: level(instrument.global_volume / 2),
        volume_envelope,
        pan_envelope,
        tone,
        fade: instrument.fade.min(DEFAULT_FADE),
        new_note: match instrument.new_note {
            1 => NewNote::Continue,
            2 => NewNote::Release,
            3 => NewNote::Fade,
            _ => NewNote::Cut,
        },
        duplicate_check: duplicates.map(|duplicates| DuplicateCheck {
            duplicates,
            action: match instrument.duplicate_action {
                1 => DuplicateAction::Release,
                2 => DuplicateAction::Fade,
                _ => DuplicateAction::Cut,
            },
        }),
        volume_swing: instrument.volume_swing,
        pan_swing: level(instrument.pan_swing),
        cutoff: instrument.cutoff,
        resonance: instrument.resonance,
    }
}

/// Converts an envelope, and gives the differences. `shift` is the difference between a value in
/// the song and a value in the file. The result is `None` if the envelope is off.
fn convert_envelope(
    raw: &read::Envelope,
    min: i8,
    max: i8,
    shift: i8,
) -> Option<(Envelope, Vec<&'static str>)> {
    if !raw.is_on {
        return None;
    }
    let mut reasons = Vec::new();
    let mut points: Vec<Point> = Vec::new();
    for &(tick, value) in &raw.points {
        let first = points.last().map_or(0, |last| last.tick + 1);
        let last = if points.is_empty() { 0 } else { LAST_TICK };
        points.push(Point {
            tick: tick.min(last).max(first),
            value: value.saturating_add(shift).clamp(min, max),
        });
    }
    if points
        .iter()
        .zip(&raw.points)
        .any(|(point, raw)| point.tick != raw.0)
    {
        reasons.push("two points of an envelope are at the same tick, or a point is too late. The text moves them");
    }
    if raw.points.len() == 1 && raw.looping.is_none() {
        reasons.push("an envelope in the language has two points or more. The fade-out starts one tick later");
    }
    let mut looping = raw.looping;
    let sustain = raw.sustain;
    if let Some((point, _)) = looping.filter(|(first, last)| first == last) {
        // A loop with one point holds the envelope, and the subsequent points never play.
        if usize::from(point) + 1 == MAX_POINTS {
            reasons.push("an envelope has a loop with only its last point, and it has no space for the second point of the loop. The text has no loop, so the fade-out starts at the end of the envelope");
            looping = None;
        } else if sustain.is_none_or(|(_, last)| last <= point) {
            points.truncate(usize::from(point) + 1);
            looping = Some((point, point + 1));
        } else {
            reasons.push("the language has no loop with one point before the sustain of an envelope. The text has no loop");
            looping = None;
        }
    }
    let needed = looping.map_or(2, |(_, last)| usize::from(last) + 1).max(2);
    if let Some(&last) = points.last().filter(|_| points.len() < needed) {
        points.push(Point {
            tick: last.tick + 1,
            ..last
        });
    }
    let span = |(first, last)| Span { first, last };
    Some((
        Envelope {
            points,
            looping: looping.map(span),
            sustain: sustain.map(span),
        },
        reasons,
    ))
}

/// Converts the audio and the loop of a sample.
fn convert_audio(sample: &read::Sample, number: usize, problems: &mut Problems) -> (Audio, Loop) {
    let place = format!("sample {number}");
    let mut report = |is_found: bool, reason: &str| {
        if is_found {
            problems.add(reason, &place);
        }
    };
    report(
        sample.is_damaged,
        "the module does not contain all the audio of the sample. The file has only the first part",
    );
    report(
        sample.is_stereo,
        "the sample is stereo. The file has the average of the two channels",
    );
    report(
        sample.has_vibrato,
        "the language has no automatic vibrato of a sample",
    );
    report(
        sample.sustain.is_some(),
        "the language has no loop that ends at the release of the note. The text has a loop that does not end",
    );
    let mut frames: Vec<i16> = sample
        .frames
        .iter()
        .map(|&frame| {
            // The language has only one volume for a sample, so this volume changes the audio.
            (f64::from(frame) * f64::from(sample.global_volume) / 64.0).round() as i16
        })
        .collect();
    let looping = match sample.looping.or(sample.sustain) {
        None => Loop::Off,
        Some(read::Loop {
            start,
            end,
            is_ping_pong,
        }) => {
            let mut end = end;
            if is_ping_pong {
                // The way back does not play the first frame of the loop again.
                let (first, last) = (start as usize + 1, end as usize);
                let back: Vec<i16> = frames[first..last].iter().rev().copied().collect();
                frames.truncate(last);
                frames.extend(back);
                end = frames.len() as u32;
            }
            if start == 0 && end as usize == frames.len() {
                Loop::All
            } else {
                Loop::Range { start, end }
            }
        }
    };
    (
        Audio {
            rate: sample.rate,
            frames,
        },
        looping,
    )
}
