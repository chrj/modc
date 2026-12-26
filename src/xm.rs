//! A writer for FastTracker 2 (XM) modules.
//!
//! The module uses 16-bit samples and linear slides. XM does not have all the features of
//! Impulse Tracker. If a part of the song has no equivalent, the writer reports an error.

mod cells;
mod flow;

use cells::{Cell, Rules, State, Track, Tuning};
use flow::Step;

use crate::module::{
    self, assign_channels, c5_speed, check_limit, loop_range, number_sounds, pattern_voices, text,
    Voice,
};
use crate::parse::{Places, Position};
use crate::song::{
    Envelope, Instrument, Level, NewNote, Note, Pattern, Sample, Song, Source, Tone,
};
use crate::wav::Audio;

const FORMAT: &str = "XM";
const MAX_CHANNELS: usize = 32;
const MAX_INSTRUMENTS: usize = 128;
const MAX_INSTRUMENT_SAMPLES: usize = 16;
const MAX_PATTERNS: usize = 256;
const MAX_ORDER: usize = 256;
const MAX_POINTS: usize = 12;
const MAX_SPEED: u8 = 31;

const VERSION: u16 = 0x0104;
const HEADER_SIZE: u32 = 276;
const PATTERN_HEADER_SIZE: u32 = 9;
const INSTRUMENT_SIZE: u32 = 263;
const SAMPLE_HEADER_SIZE: u32 = 40;
const LINEAR_SLIDES: u16 = 1;

const ENVELOPE_ON: u8 = 1;
const ENVELOPE_SUSTAIN: u8 = 2;
const ENVELOPE_LOOP: u8 = 4;
const SAMPLE_LOOP: u8 = 1;
const SAMPLE_16_BIT: u8 = 16;
const PAN_CENTER: u8 = 128;
/// The length of a fade-out is 1024 / `fade` ticks in the song, and 32768 / value ticks in XM.
const FADE_SCALE: u16 = 32;

/// The playback rate of `C-5` for a sample without a transposition.
const BASE_RATE: f64 = 8363.0;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The parts of the song that XM cannot contain, in the order of the source text.
    Unsupported(Vec<Problem>),
    Module(module::Error),
}

impl From<module::Error> for Error {
    fn from(error: module::Error) -> Error {
        Error::Module(error)
    }
}

/// A part of the song that XM cannot contain.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Problem {
    pub at: Position,
    pub reason: String,
}

/// Makes the bytes of an XM module. `audio` has one item for each sample of the song.
///
/// If `is_strict` is true, an effect with a different sound in XM is an error.
pub fn write(
    song: &Song,
    places: &Places,
    audio: &[Audio],
    is_strict: bool,
) -> Result<Vec<u8>, Error> {
    let voices = assign_channels(&song.patterns);
    let sounds = all_sounds(song, &voices);
    check_limit(FORMAT, "channels", voices.len(), MAX_CHANNELS)?;
    check_limit(
        FORMAT,
        "instruments and samples",
        sounds.len(),
        MAX_INSTRUMENTS,
    )?;
    check_limit(FORMAT, "patterns", song.patterns.len(), MAX_PATTERNS)?;
    check_limit(FORMAT, "entries in the order", song.order.len(), MAX_ORDER)?;
    let tunings: Vec<Tuning> = song
        .samples
        .iter()
        .zip(audio)
        .map(|(sample, audio)| tuning(c5_speed(sample, audio.rate)))
        .collect();

    let mut problems = Vec::new();
    if song.speed > MAX_SPEED {
        problems.push(Problem {
            at: places.song,
            reason: format!(
                "the limit of the speed in XM is {MAX_SPEED}, but the song has the speed {}",
                song.speed
            ),
        });
    }
    let instruments: Vec<Sound> = sounds
        .iter()
        .map(|&source| {
            let (sound, reasons) = sound(song, source);
            if let Source::Instrument(index) = source {
                let at = places.instruments[index];
                problems.extend(reasons.into_iter().map(|reason| Problem { at, reason }));
            }
            sound
        })
        .collect();
    let rules = Rules::new(song, is_strict);
    let translation = Translation {
        song,
        places,
        voices: &voices,
        sounds: &sounds,
        tunings: &tunings,
        rules: &rules,
        steps: &flow::steps(song),
    };
    let channels = channel_count(&voices);
    let mut patterns: Vec<Vec<Cell>> = song
        .patterns
        .iter()
        .map(|pattern| vec![Cell::default(); pattern.rows * channels])
        .collect();
    for channel in 0..voices.len() {
        problems.extend(translation.channel(channel, &mut patterns));
    }
    for (pattern, places) in song.patterns.iter().zip(&places.cells) {
        problems.extend(translation.jumps(pattern, places));
        problems.extend(mixed_rows(pattern, places));
    }
    if !problems.is_empty() {
        problems.sort();
        // The notes of a chord and the echo of a note have the same position.
        problems.dedup();
        return Err(Error::Unsupported(problems));
    }

    let mut out = header(song, channels, sounds.len());
    for (pattern, cells) in song.patterns.iter().zip(&patterns) {
        out.extend(pack_pattern(pattern.rows, cells));
    }
    for instrument in &instruments {
        out.extend(instrument.write(song, audio, &tunings)?);
    }
    Ok(out)
}

/// Finds the effects that have a different sound in XM. The result has one item for each
/// difference, with the first position in the source text.
pub fn differences(song: &Song, places: &Places) -> Vec<Problem> {
    let rules = Rules::new(song, false);
    let mut found: Vec<Problem> = Vec::new();
    for (pattern, places) in song.patterns.iter().zip(&places.cells) {
        for (track, places) in pattern.tracks.iter().zip(places) {
            for (cell, &at) in track.cells.iter().zip(places) {
                let Some(difference) = cell.effect.and_then(|e| rules.difference(e)) else {
                    continue;
                };
                let reason = format!(
                    "in XM, {difference}. This is the first use. To find all uses, compile with `--strict`"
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

/// The instruments of the module. A plain sample is an instrument without envelopes.
fn all_sounds(song: &Song, voices: &[Voice]) -> Vec<Source> {
    let mut sounds = number_sounds(song, voices);
    // The other writer also keeps the samples that no track uses.
    for index in 0..song.samples.len() {
        let is_in_instrument = song
            .instruments
            .iter()
            .flat_map(|instrument| &instrument.zones)
            .any(|zone| zone.sample == index);
        if !is_in_instrument && !sounds.contains(&Source::Sample(index)) {
            sounds.push(Source::Sample(index));
        }
    }
    sounds
}

/// FastTracker 2 has only even numbers of channels.
fn channel_count(voices: &[Voice]) -> usize {
    voices.len().next_multiple_of(2).max(2)
}

/// Gives the transposition for the playback rate of `C-5`.
///
/// A player uses only steps of 1/16 semitone.
fn tuning(rate: u32) -> Tuning {
    let sixteenths = (f64::from(rate) / BASE_RATE).log2() * 12.0 * 16.0;
    let sixteenths = sixteenths.round() as i32;
    let semitones = (sixteenths + 8).div_euclid(16);
    Tuning {
        semitones,
        fine: ((sixteenths - semitones * 16) * 8) as i8,
    }
}

struct Translation<'a> {
    song: &'a Song,
    places: &'a Places,
    voices: &'a [Voice],
    sounds: &'a [Source],
    tunings: &'a [Tuning],
    rules: &'a Rules,
    steps: &'a [Step],
}

impl Translation<'_> {
    /// Translates all cells of a channel, and gives the cells that XM cannot contain. `patterns`
    /// has the cells of each pattern, row by row, with one cell for each channel.
    fn channel(&self, channel: usize, patterns: &mut [Vec<Cell>]) -> Vec<Problem> {
        let voice = self.voices[channel];
        let Some(sound) = self.sounds.iter().position(|sound| *sound == voice.source) else {
            return Vec::new();
        };
        let number = sound as u8 + 1;
        let mut track = Track::new(self.song, voice, self.tunings, number, self.rules);
        // The position of the track in each pattern.
        let positions: Vec<Option<usize>> = self
            .song
            .patterns
            .iter()
            .map(|pattern| pattern_voices(pattern).position(|v| v == voice))
            .collect();
        let states = self.states(&mut track, &positions);

        let mut problems = Vec::new();
        for (index, pattern) in self.song.patterns.iter().enumerate() {
            let Some(position) = positions[index] else {
                continue;
            };
            track.state = State::START;
            for (row, cell) in pattern.tracks[position].cells.iter().enumerate() {
                // A row that never plays comes after the previous row.
                track.state = states[index][row].unwrap_or(track.state);
                match track.next(row, cell) {
                    Ok(cell) => patterns[index][row * channel_count(self.voices) + channel] = cell,
                    Err(reason) => problems.push(Problem {
                        at: self.places.cells[index][position][row],
                        reason,
                    }),
                }
            }
        }
        problems
    }

    /// Finds the state of a channel before each row of each pattern, for all uses of the pattern.
    fn states(&self, track: &mut Track, positions: &[Option<usize>]) -> Vec<Vec<Option<State>>> {
        let states = flow::states(self.steps, |step, state| {
            let Some(position) = positions[step.pattern] else {
                return state;
            };
            track.state = state;
            let cell = &self.song.patterns[step.pattern].tracks[position].cells[step.row];
            // `Translation::channel` translates the cell again and reports its error.
            let _ = track.next(step.row, cell);
            track.state
        });
        let mut rows: Vec<Vec<Option<State>>> = self
            .song
            .patterns
            .iter()
            .map(|pattern| vec![None; pattern.rows])
            .collect();
        for (step, state) in self.steps.iter().zip(states) {
            let row = &mut rows[step.pattern][step.row];
            *row = match (*row, state) {
                (Some(a), Some(b)) => Some(a.or(b)),
                (a, b) => a.or(b),
            };
        }
        rows
    }

    /// Finds the rows where a player ignores the row number of `C`, because a `B` follows it.
    fn jumps(&self, pattern: &Pattern, places: &[Vec<Position>]) -> Vec<Problem> {
        let channels: Vec<Option<usize>> = pattern_voices(pattern)
            .map(|voice| self.voices.iter().position(|v| *v == voice))
            .collect();
        let find = |row: usize, letter: char| {
            let tracks = pattern.tracks.iter().zip(&channels).enumerate();
            tracks.filter_map(move |(position, (track, &channel))| {
                let effect = track.cells[row].effect?;
                let is_match =
                    effect.letter() == letter && (letter == 'B' || effect.parameter() > 0);
                is_match.then_some((channel, position))
            })
        };
        (0..pattern.rows)
            .filter_map(|row| {
                let first = find(row, 'C').map(|(channel, _)| channel).min()?;
                let (_, position) = find(row, 'B').find(|&(channel, _)| channel > first)?;
                Some(Problem {
                    at: places[position][row],
                    reason: "in XM, `B` removes the row number of a `C` on a previous channel. Write `B` in a track before the track with `C`".to_string(),
                })
            })
            .collect()
    }
}

/// Finds the rows with two effects that XM can only play in different rows.
fn mixed_rows(pattern: &Pattern, places: &[Vec<Position>]) -> Vec<Problem> {
    let mut problems = Vec::new();
    for row in 0..pattern.rows {
        let has = |letters: &str| {
            let mut effects = pattern.tracks.iter().filter_map(|t| t.cells[row].effect);
            effects.any(|effect| letters.contains(effect.letter()))
        };
        let has_loop_end = flow::has_loop_end(pattern, row);
        for (track, places) in pattern.tracks.iter().zip(places) {
            let effect = track.cells[row].effect.map(|e| (e.letter(), e.parameter()));
            let reason = match effect {
                Some(('S', 0xB1..=0xBF)) if has("BC") => "in XM, a loop does not end correctly in a row with `B` or `C`. Write `B` or `C` in a different row",
                Some(('S', 0xE1..=0xEF)) if has_loop_end => "in XM, a loop does not end correctly in a row that `SE` repeats. Write `SE` in a different row",
                Some(('S', 0xE1..=0xEF)) if has("DEFGKLP") => "in XM, a slide has a different length in a row that `SE` repeats. Write `SE` in a row without a slide",
                _ => continue,
            };
            problems.push(Problem {
                at: places[row],
                reason: reason.to_string(),
            });
        }
    }
    problems
}

/// An envelope with the points and the marks of XM.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Shape {
    points: Vec<(u16, u8)>,
    sustain: Option<u8>,
    looping: Option<(u8, u8)>,
}

/// An instrument of the module.
#[derive(Debug, PartialEq, Eq)]
struct Sound {
    name: String,
    /// The index in `samples` for each note.
    notes: [u8; 96],
    /// Indexes into `Song::samples`.
    samples: Vec<usize>,
    volume: Shape,
    pan: Shape,
    fade: u16,
}

/// Makes the instrument for a sound, and gives the reasons that XM cannot contain it.
fn sound(song: &Song, source: Source) -> (Sound, Vec<String>) {
    let mut reasons = Vec::new();
    let sound = match source {
        Source::Sample(index) => Sound {
            name: song.samples[index].name.clone(),
            notes: [0; 96],
            samples: vec![index],
            volume: Shape::default(),
            pan: Shape::default(),
            fade: 0,
        },
        Source::Instrument(index) => {
            let instrument = &song.instruments[index];
            reasons.extend(missing_options(instrument));
            reasons.extend(mixed_pans(song, instrument));
            let (volume, fade) = volume_shape(instrument);
            let pan = instrument
                .pan_envelope
                .as_ref()
                .map_or(Ok(Shape::default()), |envelope| {
                    shape(envelope, |value| value + 32)
                });
            let mut check = |shape: Result<Shape, String>, option: &str| {
                shape.unwrap_or_else(|reason| {
                    reasons.push(format!("XM cannot contain `{option}`: {reason}"));
                    Shape::default()
                })
            };
            Sound {
                name: instrument.name.clone(),
                notes: note_map(instrument),
                samples: instrument.zones.iter().map(|zone| zone.sample).collect(),
                volume: check(volume, "volume-envelope"),
                pan: check(pan, "pan-envelope"),
                fade,
            }
        }
    };
    (sound, reasons)
}

/// Finds the options of an instrument that XM does not have.
fn missing_options(instrument: &Instrument) -> Vec<String> {
    let mut reasons: Vec<String> = [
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
        format!("XM has no equivalent for the option `{option}`. Remove it, or write an IT module")
    })
    .collect();
    if instrument.zones.len() > MAX_INSTRUMENT_SAMPLES {
        reasons.push(format!(
            "the instrument has {} samples, but the limit in XM is {MAX_INSTRUMENT_SAMPLES}",
            instrument.zones.len()
        ));
    }
    reasons
}

/// A sample without a pan keeps the pan of the previous note, but XM has a pan for each sample.
fn mixed_pans(song: &Song, instrument: &Instrument) -> Option<String> {
    let has_pan = |zone: &crate::song::Zone| song.samples[zone.sample].pan.is_some();
    let count = instrument.zones.iter().filter(|zone| has_pan(zone)).count();
    (count > 0 && count < instrument.zones.len()).then(|| {
        "in XM, each sample has a pan. Give the option `pan` to all samples of the instrument, or to none".to_string()
    })
}

fn note_map(instrument: &Instrument) -> [u8; 96] {
    let mut map = [0; 96];
    // The first note of XM is `C-1`.
    let notes = (0..=i32::from(Note::MAX.number()))
        .filter_map(|semitones| Note::MIN.transpose(semitones))
        .skip(12);
    for (slot, note) in map.iter_mut().zip(notes) {
        let zone = instrument.zones.iter().position(|zone| zone.contains(note));
        *slot = zone.unwrap_or(0) as u8;
    }
    map
}

/// Makes the volume envelope and the fade-out value.
///
/// The envelope also contains the volume of the instrument, because XM does not have this option.
/// Each instrument has an envelope, because a release stops the note immediately without one.
fn volume_shape(instrument: &Instrument) -> (Result<Shape, String>, u16) {
    let full = i32::from(Level::MAX.value());
    let scale = |value: i32| (value * i32::from(instrument.volume.value()) + full / 2) / full;
    let fade = instrument.fade * FADE_SCALE;
    let Some(envelope) = &instrument.volume_envelope else {
        let volume = instrument.volume.value();
        let shape = Shape {
            points: vec![(0, volume), (1, volume)],
            ..Shape::default()
        };
        return (Ok(shape), fade);
    };
    if envelope.looping.is_some() {
        return (shape(envelope, scale), fade);
    }
    // Without a loop, the fade-out starts at the last point and not at the release. Thus it is a
    // part of the envelope.
    let mut envelope = envelope.clone();
    if let Some(&last) = envelope.points.last() {
        if last.value > 0 && instrument.fade > 0 {
            envelope.points.push(crate::song::Point {
                tick: last.tick + 1024_u16.div_ceil(instrument.fade),
                value: 0,
            });
        }
    }
    (shape(&envelope, scale), 0)
}

/// Translates an envelope. `scale` gives the value in XM, from 0 to 64.
fn shape(envelope: &Envelope, scale: impl Fn(i32) -> i32) -> Result<Shape, String> {
    let point = |tick: u16, value: i8| (tick, scale(i32::from(value)) as u8);
    let mut points: Vec<(u16, u8)> = envelope
        .points
        .iter()
        .map(|p| point(p.tick, p.value))
        .collect();
    let sustain = match envelope.sustain {
        None => None,
        Some(span) if span.first == span.last => Some(span.first),
        Some(_) => return Err("the sustain has two points. Use one point".to_string()),
    };
    let looping = envelope.looping.map(|span| {
        // The note does not come to the points after the loop. In XM, the last tick of a loop
        // does not play, so the loop has one more point.
        points.truncate(usize::from(span.last) + 1);
        let last = envelope.points[usize::from(span.last)];
        let first = envelope.points[usize::from(span.first)];
        points.push(point(last.tick + 1, first.value));
        (span.first, span.last + 1)
    });
    if let (Some(sustain), Some((_, end))) = (sustain, looping) {
        if sustain + 1 >= end {
            return Err(
                "the sustain must be before the last point of the loop. Move the sustain"
                    .to_string(),
            );
        }
    }
    if points.len() > MAX_POINTS {
        return Err(format!(
            "it needs {} points with its loop or its fade-out, but the limit is {MAX_POINTS}. Remove points",
            points.len()
        ));
    }
    Ok(Shape {
        points,
        sustain,
        looping,
    })
}

impl Shape {
    fn flags(&self) -> u8 {
        let flag = |is_on: bool, flag| if is_on { flag } else { 0 };
        flag(!self.points.is_empty(), ENVELOPE_ON)
            | flag(self.sustain.is_some(), ENVELOPE_SUSTAIN)
            | flag(self.looping.is_some(), ENVELOPE_LOOP)
    }

    fn marks(&self) -> [u8; 3] {
        let (first, last) = self.looping.unwrap_or_default();
        [self.sustain.unwrap_or_default(), first, last]
    }

    fn table(&self) -> [u8; 48] {
        let mut out = [0; 48];
        for (slot, (tick, value)) in out.as_chunks_mut::<4>().0.iter_mut().zip(&self.points) {
            let [low, high] = tick.to_le_bytes();
            *slot = [low, high, *value, 0];
        }
        out
    }
}

impl Sound {
    fn write(
        &self,
        song: &Song,
        audio: &[Audio],
        tunings: &[Tuning],
    ) -> Result<Vec<u8>, module::Error> {
        let mut out = INSTRUMENT_SIZE.to_le_bytes().to_vec();
        out.extend(text::<22>(&self.name));
        out.push(0);
        out.extend((self.samples.len() as u16).to_le_bytes());
        out.extend(SAMPLE_HEADER_SIZE.to_le_bytes());
        out.extend(self.notes);
        out.extend(self.volume.table());
        out.extend(self.pan.table());
        out.extend([self.volume.points.len() as u8, self.pan.points.len() as u8]);
        out.extend(self.volume.marks());
        out.extend(self.pan.marks());
        out.extend([self.volume.flags(), self.pan.flags()]);
        // The instrument has no vibrato.
        out.extend([0; 4]);
        out.extend(self.fade.to_le_bytes());
        out.resize(INSTRUMENT_SIZE as usize, 0);
        for &index in &self.samples {
            out.extend(sample_header(
                &song.samples[index],
                &audio[index],
                tunings[index],
            )?);
        }
        for &index in &self.samples {
            out.extend(frame_steps(&audio[index].frames));
        }
        Ok(out)
    }
}

/// The sample data contains the difference between each frame and the previous frame.
fn frame_steps(frames: &[i16]) -> impl Iterator<Item = u8> + '_ {
    let previous = std::iter::once(&0).chain(frames);
    frames
        .iter()
        .zip(previous)
        .flat_map(|(frame, previous)| frame.wrapping_sub(*previous).to_le_bytes())
}

fn sample_header(sample: &Sample, audio: &Audio, tuning: Tuning) -> Result<Vec<u8>, module::Error> {
    let bytes = |frames: u32| frames.checked_mul(2).ok_or(module::Error::TooLarge);
    let frames = u32::try_from(audio.frames.len()).map_err(|_| module::Error::TooLarge)?;
    let (flag, start, end) = match loop_range(sample, audio)? {
        None => (0, 0, 0),
        Some((start, end)) => (SAMPLE_LOOP, start, end),
    };
    let mut out = Vec::new();
    for value in [bytes(frames)?, bytes(start)?, bytes(end - start)?] {
        out.extend(value.to_le_bytes());
    }
    let pan = sample
        .pan
        .map_or(PAN_CENTER, |pan| pan.value().saturating_mul(4));
    // If the transposition is out of range, a note of the sample is an error.
    let semitones = tuning.semitones.clamp(i8::MIN.into(), i8::MAX.into()) as i8;
    out.push(sample.volume.value());
    out.extend(tuning.fine.to_le_bytes());
    out.extend([flag | SAMPLE_16_BIT, pan]);
    out.extend(semitones.to_le_bytes());
    out.push(0);
    out.extend(text::<22>(&sample.name));
    Ok(out)
}

fn header(song: &Song, channels: usize, instruments: usize) -> Vec<u8> {
    let mut out = b"Extended Module: ".to_vec();
    out.extend(text::<20>(&song.title));
    out.push(0x1A);
    out.extend(text::<20>("modc"));
    out.extend(VERSION.to_le_bytes());
    out.extend(HEADER_SIZE.to_le_bytes());
    for value in [
        song.order.len() as u16,
        // The song starts again at its first entry.
        0,
        channels as u16,
        song.patterns.len() as u16,
        instruments as u16,
        LINEAR_SLIDES,
        song.speed.into(),
        song.tempo.into(),
    ] {
        out.extend(value.to_le_bytes());
    }
    let mut order = [0; MAX_ORDER];
    for (slot, &index) in order.iter_mut().zip(&song.order) {
        *slot = index as u8;
    }
    out.extend(order);
    out
}

fn pack_pattern(rows: usize, cells: &[Cell]) -> Vec<u8> {
    let data: Vec<u8> = cells.iter().flat_map(pack_cell).collect();
    let mut out = PATTERN_HEADER_SIZE.to_le_bytes().to_vec();
    out.push(0);
    out.extend((rows as u16).to_le_bytes());
    // 200 rows of 32 channels with 6 bytes are always less than 65536 bytes.
    out.extend((data.len() as u16).to_le_bytes());
    out.extend(data);
    out
}

/// The first byte contains a bit for each field that follows.
fn pack_cell(cell: &Cell) -> Vec<u8> {
    let mut out = vec![0x80];
    let fields = [
        cell.note,
        cell.instrument,
        cell.volume,
        cell.effect,
        cell.parameter,
    ];
    for (bit, field) in fields.into_iter().enumerate() {
        if field > 0 {
            out[0] |= 1 << bit;
            out.push(field);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn audio(rate: u32, frames: &[i16]) -> Audio {
        Audio {
            rate,
            frames: frames.to_vec(),
        }
    }

    fn compile(source: &str, audio: &[Audio]) -> Result<Vec<u8>, Error> {
        let (song, places) = parse::parse(source).unwrap();
        write(&song, &places, audio, false)
    }

    /// Gives the problems of a song, with a sample `s` and a pattern of 32 rows.
    fn problems(source: &str) -> Vec<String> {
        let samples = source.matches("sample ").count();
        match compile(source, &vec![audio(8363, &[0; 9]); samples]) {
            Err(Error::Unsupported(problems)) => problems
                .iter()
                .map(|Problem { at, reason }| format!("{}:{}: {reason}", at.line, at.column))
                .collect(),
            other => panic!("{source}\n{other:?}"),
        }
    }

    #[test]
    fn writes_each_part() {
        let source = concat!(
            "song \"Tiny\" tempo=140 speed=3\n",
            "sample a \"a.wav\" volume=40 pan=10 root=C-4 loop=1..3\n",
            "pattern p rows=32 {\n",
            "a: C-5:32/A02 ^^ .*30\n",
            "}\n",
            "order p*2\n",
        );
        let bytes = compile(source, &[audio(8363, &[1, 3, 2, 258])]).unwrap();
        assert_eq!(&bytes[..22], b"Extended Module: Tiny\0");
        assert_eq!(bytes[37], 26);
        assert_eq!(&bytes[38..43], b"modc\0");
        assert_eq!(&bytes[58..64], [4, 1, 20, 1, 0, 0]);
        // The order, the restart, 2 channels, 1 pattern, 1 instrument, the slides and the speeds.
        assert_eq!(
            &bytes[64..80],
            [2, 0, 0, 0, 2, 0, 1, 0, 1, 0, 1, 0, 3, 0, 140, 0]
        );
        assert_eq!(&bytes[80..336], [0; 256]);

        // 64 cells. Two of them have fields.
        assert_eq!(&bytes[336..345], [9, 0, 0, 0, 0, 32, 0, 70, 0]);
        let pattern = &bytes[345..345 + 70];
        assert_eq!(&pattern[..9], [0x9F, 49, 1, 48, 15, 2, 0x80, 0x84, 16]);
        assert_eq!(pattern[9..], [0x80; 61]);

        let instrument = &bytes[415..];
        assert_eq!(&instrument[..6], [7, 1, 0, 0, b'a', 0]);
        assert_eq!(&instrument[26..33], [0, 1, 0, 40, 0, 0, 0]);
        assert_eq!(instrument[33..263], [0; 230]);
        let sample = &instrument[263..];
        assert_eq!(&sample[..12], [8, 0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0]);
        // The volume, the fine tuning, the loop with 16 bits, the pan and the transposition.
        assert_eq!(&sample[12..20], [40, 0, 17, 40, 12, 0, b'a', 0]);
        // The differences between the frames.
        assert_eq!(&sample[40..], [1, 0, 2, 0, 255, 255, 0, 1]);
    }

    #[test]
    fn writes_the_samples_of_an_instrument() {
        let source = concat!(
            "song \"T\"\nsample unused \"u\"\nsample a \"a\"\nsample b \"b\"\n",
            "instrument i a:..B-1 b:C-2.. volume=32\n",
            "pattern p rows=32 {\ni: C-2 .*31\n}\norder p",
        );
        let frames = [audio(8363, &[0]), audio(8363, &[5]), audio(8363, &[6])];
        let bytes = compile(source, &frames).unwrap();
        // The instrument `i` and the sample that no track uses.
        assert_eq!(bytes[72], 2);
        let instrument = &bytes[345 + 64 + 2..];
        assert_eq!(&instrument[27..29], [2, 0]);
        assert_eq!(
            &instrument[33..47],
            [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1]
        );
        // Without a volume envelope, a release has an envelope with the volume 32.
        assert_eq!(&instrument[129..137], [0, 0, 32, 0, 1, 0, 32, 0]);
        assert_eq!(
            &instrument[225..241],
            [2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 32]
        );
        assert_eq!(&instrument[263 + 80..263 + 84], [5, 0, 6, 0]);
        assert_eq!(&instrument[263 + 84 + 4..][..7], b"unused\0");
    }

    #[test]
    fn calculates_the_transposition() {
        let cases = [
            (8363, 0, 0),
            (16726, 12, 0),
            (44100, 29, -24),
            (4181, -12, 0),
            (8500, 0, 40),
        ];
        for (rate, semitones, fine) in cases {
            assert_eq!(tuning(rate), Tuning { semitones, fine }, "{rate}");
        }
    }

    /// The volume envelope and the fade-out of an instrument with these options.
    fn volume(options: &str) -> (Result<Shape, String>, u16) {
        let source = format!(
            "song \"T\"\nsample s \"s\"\ninstrument i s {options}\npattern p rows=32 {{\ni: x .*31\n}}\norder p"
        );
        let (song, _) = parse::parse(&source).unwrap();
        volume_shape(&song.instruments[0])
    }

    #[test]
    fn translates_volume_envelopes() {
        type Case = (
            &'static str,
            &'static [(u16, u8)],
            Option<u8>,
            Option<(u8, u8)>,
            u16,
        );
        let cases: [Case; 6] = [
            ("fade=64", &[(0, 64), (1, 64)], None, None, 2048),
            (
                "volume-envelope=0:64,9:0",
                &[(0, 64), (9, 0)],
                None,
                None,
                0,
            ),
            // The fade-out of 16 ticks starts at the last point.
            (
                "volume-envelope=0:0,4:64:sustain,9:32 fade=64",
                &[(0, 0), (4, 64), (9, 32), (25, 0)],
                Some(1),
                None,
                0,
            ),
            (
                "volume-envelope=0:64,9:32 fade=0",
                &[(0, 64), (9, 32)],
                None,
                None,
                0,
            ),
            // The loop has one more tick, and the points after it do not play.
            (
                "volume-envelope=0:64:loop,4:20:sustain,8:60:loop,9:0 fade=1",
                &[(0, 64), (4, 20), (8, 60), (9, 64)],
                Some(1),
                Some((0, 3)),
                32,
            ),
            // The volume of the instrument is a part of the envelope.
            (
                "volume-envelope=0:64,9:32,20:0 volume=11",
                &[(0, 11), (9, 6), (20, 0)],
                None,
                None,
                0,
            ),
        ];
        for (options, points, sustain, looping, fade) in cases {
            let shape = Shape {
                points: points.to_vec(),
                sustain,
                looping,
            };
            assert_eq!(volume(options), (Ok(shape), fade), "{options}");
        }
    }

    #[test]
    fn reports_envelopes_without_an_equivalent() {
        let points: Vec<String> = (0..12).map(|n| format!("{n}:9")).collect();
        let cases = [
            (
                "volume-envelope=0:9:sustain,5:3:sustain".to_string(),
                "the sustain has two points",
            ),
            (
                "volume-envelope=0:9:loop,5:3:loop:sustain".to_string(),
                "the sustain must be before the last point of the loop",
            ),
            (
                "volume-envelope=0:9:loop,5:3:loop,9:0:sustain".to_string(),
                "the sustain must be before the last point of the loop",
            ),
            (
                format!("volume-envelope={}", points.join(",")),
                "it needs 13 points",
            ),
        ];
        for (options, expected) in cases {
            let error = volume(&options).0.unwrap_err();
            assert!(error.starts_with(expected), "{options}: {error}");
        }
    }

    #[test]
    fn reports_all_the_parts_without_an_equivalent() {
        let source = concat!(
            "song \"T\" speed=40\n",
            "sample s \"s\"\n",
            "sample p \"p\" pan=9\n",
            "instrument i s:..B-4 p:C-5.. cutoff=9 new-note=fade\n",
            "pattern q rows=32 {\n",
            "s chords=channels: C-9maj/M20 .*31\n",
            "p: C05 .*31\n",
            "p: B00 .*31\n",
            "}\n",
            "order q\n",
        );
        let expected = [
            "1:1: the limit of the speed in XM is 31, but the song has the speed 40",
            "4:1: XM has no equivalent for the option `cutoff`",
            "4:1: XM has no equivalent for the option `new-note`",
            "4:1: in XM, each sample has a pan",
            "6:20: XM has only the notes `C-1` to `B-8`, but not `C-9`",
            "6:20: XM has only the notes `C-1` to `B-8`, but not `E-9`",
            "6:20: XM has only the notes `C-1` to `B-8`, but not `G-9`",
            "8:4: in XM, `B` removes the row number of a `C`",
        ];
        let problems = problems(source);
        assert_eq!(problems.len(), expected.len(), "{problems:#?}");
        for (problem, expected) in problems.iter().zip(expected) {
            assert!(problem.starts_with(expected), "{problem}");
        }
    }

    #[test]
    fn reports_a_use_of_a_pattern_after_a_note_and_after_a_silence() {
        let song = |order: &str| {
            format!("song \"T\"\nsample s \"s\" loop=all\npattern a rows=32 {{\ns: x .*31\n}}\npattern b rows=32 {{\ns: :20 .*30 ^^\n}}\norder {order}")
        };
        let audio = [audio(8363, &[0; 9])];
        assert!(compile(&song("a b a b"), &audio).is_ok());
        assert!(problems(&song("a b b"))[0].starts_with("7:4: this cell can come after a note"));
    }

    /// A song with the patterns `a` and `b` in the order `a b`.
    fn two_patterns(a: &str, b: &str) -> String {
        format!(
            "song \"T\"\nsample s \"s\" loop=all volume=40\npattern a rows=32 {{\ns: {a}\n}}\npattern b rows=32 {{\ns: {b}\n}}\norder a b"
        )
    }

    #[test]
    fn follows_the_jumps_and_the_loops() {
        // A row of the pattern `b`, with the note, the instrument, the volume, the effect and the
        // parameter of its cell.
        let cases = [
            // The `^^` after the jump does not play, so the note of `a` continues.
            ("C-5 C00 ^^ .*29", "E-5/G08 .*31", 0, [53, 0, 56, 3, 8]),
            ("C-5 C00 ^^ .*29", ":20 .*31", 0, [0, 0, 36, 0, 0]),
            ("C-5 B01 ^^ .*29", ":20 .*31", 0, [0, 0, 36, 0, 0]),
            // The first note of `b` does not play, so the slide starts a note.
            (".*31 C04", "C-5 .*3 E-5/G08 .*27", 4, [53, 1, 0, 0, 0]),
            // All ways to the cell have the same parameter.
            ("C-5 .*31", "C-5/D04 D00 .*30", 1, [0, 0, 0, 10, 4]),
        ];
        for (a, b, row, expected) in cases {
            let song = two_patterns(a, b);
            let bytes = compile(&song, &[audio(8363, &[0; 9])]).unwrap();
            // The packed cells of `a`, and then the header of `b`.
            let start = 336 + 9 + usize::from(u16::from_le_bytes([bytes[343], bytes[344]])) + 9;
            let mut cells = bytes[start..].iter().copied();
            let mut next = || -> [u8; 5] {
                let mask = cells.next().unwrap();
                std::array::from_fn(|bit| match mask >> bit & 1 {
                    1 => cells.next().unwrap(),
                    _ => 0,
                })
            };
            // Each row has 2 channels.
            assert_eq!(
                (0..=row * 2).map(|_| next()).last(),
                Some(expected),
                "{a}, {b}"
            );
        }
    }

    #[test]
    fn reports_cells_with_different_results_after_jumps() {
        let ambiguous = "this cell can come after a note and also after a silence";
        let repeat = "`D00` repeats a parameter, but this track";
        let slide = "in XM, a slide has a different length";
        let cases = [
            (":10/SB0 C-5 SB1 .*29", ".*32", "4:4: ", ambiguous),
            (":10 C-5 .*29 B00", ".*32", "4:4: ", ambiguous),
            // The jump goes to the row after `D04`.
            ("C-5 .*30 C02", "D04 . D00 .*29", "7:10: ", repeat),
            (
                "C-5 .*30 C02",
                "SB0 . SB1 .*29",
                "7:10: ",
                "in XM, a loop needs an `SB0`",
            ),
            (
                "SB0 . SB1 .*29\ns: . . C00 .*29",
                ".*32",
                "4:10: ",
                "in XM, a loop does not end correctly in a row with `B` or `C`",
            ),
            (
                "SB0 . SB1 .*29\ns: . . SE1 .*29",
                ".*32",
                "5:8: ",
                "in XM, a loop does not end correctly in a row that `SE`",
            ),
            ("C-5 D04 .*30\ns: . SE1 .*30", ".*32", "5:6: ", slide),
        ];
        for (a, b, at, reason) in cases {
            let problems = problems(&two_patterns(a, b));
            assert_eq!(problems.len(), 1, "{a}, {b}: {problems:#?}");
            assert!(
                problems[0].starts_with(&format!("{at}{reason}")),
                "{a}, {b}: {problems:#?}"
            );
        }
    }

    #[test]
    fn finds_the_first_use_of_each_difference() {
        let source = concat!(
            "song \"T\" speed=6\n",
            "sample s \"s\"\n",
            "phrase wave {\nH84 H00\n}\n",
            "pattern p rows=32 {\n",
            "s: x/K04 wave R84 J47 .*27\n",
            "s: x/D04 .*31\n",
            "}\n",
            "order p\n",
        );
        let find = |source: &str| -> Vec<String> {
            let (song, places) = parse::parse(source).unwrap();
            differences(&song, &places)
                .iter()
                .map(|Problem { at, reason }| {
                    format!("{}:{}: {}", at.line, at.column, &reason[..23])
                })
                .collect()
        };
        assert_eq!(
            find(source),
            [
                "7:4: in XM, the vibrato is s",
                "7:15: in XM, the tremolo is s"
            ]
        );
        assert_eq!(
            find(&source.replace("speed=6", "speed=5")),
            [
                "7:4: in XM, the vibrato is s",
                "7:15: in XM, the tremolo is s",
                "7:19: in XM, the notes of an ",
            ]
        );
    }

    #[test]
    fn reports_limits() {
        let song =
            "song \"T\"\nsample s \"s\" loop=2..9\npattern a rows=32 {\ns: x .*31\n}\norder a";
        let many = song.replace("s: x .*31\n", &"s: x .*31\n".repeat(33));
        let cases = [
            (
                many.as_str(),
                "the song uses 33 channels, but the XM format has a limit of 32",
            ),
            (
                song,
                "the loop of the sample `s` ends at 9, but the file has 8 frames",
            ),
        ];
        for (source, expected) in cases {
            let Err(Error::Module(error)) = compile(source, &[audio(8363, &[0; 8])]) else {
                panic!("{source}");
            };
            assert_eq!(error.to_string(), expected);
        }
    }
}
