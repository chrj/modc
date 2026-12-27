//! Converts an Impulse Tracker module to source text and WAV files.

mod cells;
mod compression;
mod print;
mod read;
mod sounds;

use std::path::{Path, PathBuf};

use crate::effect::Effect;
use crate::it;
use crate::parse::{self, MAX_ORDER};
use crate::song::{Cell, Event, Pattern, Song, Source, Track, MAX_ROWS, MIN_ROWS};
use crate::wav;

use cells::{ChannelCell, Converter, Rows, State};
use read::{Module, CHANNELS};
use sounds::Sounds;

const ORDER_SKIP: u8 = 254;
const ORDER_END: u8 = 255;
const PAN_CENTER: u8 = 32;
const PAN_SURROUND: u8 = 100;
const FULL_CHANNEL: u8 = 64;
const FULL_SONG: u8 = 128;
const MIN_TEMPO: u8 = 32;

/// The result of a conversion.
#[derive(Debug)]
pub struct Converted {
    pub source: String,
    /// The path and the bytes of each sample file.
    pub files: Vec<(PathBuf, Vec<u8>)>,
    /// The parts of the module that the text does not contain, or that have a different sound.
    pub problems: Vec<String>,
}

/// The parts of the module that have no equivalent. The list has one item for each kind.
#[derive(Debug, Default)]
struct Problems {
    items: Vec<Problem>,
}

#[derive(Debug)]
struct Problem {
    reason: String,
    /// The first position in the module.
    place: String,
    count: usize,
}

impl Problems {
    fn add(&mut self, reason: &str, place: &str) {
        match self.items.iter_mut().find(|item| item.reason == reason) {
            Some(item) => item.count += 1,
            None => self.items.push(Problem {
                reason: reason.to_string(),
                place: place.to_string(),
                count: 1,
            }),
        }
    }

    fn extend(&mut self, other: Problems) {
        for new in other.items {
            match self.items.iter_mut().find(|item| item.reason == new.reason) {
                Some(item) => item.count += new.count,
                None => self.items.push(new),
            }
        }
    }

    fn texts(self) -> Vec<String> {
        let text = |Problem {
                        reason,
                        place,
                        count,
                    }| match count {
            1 => format!("{place}: {reason}"),
            count => format!("{place}: {reason}. This is the first of {count}"),
        };
        self.items.into_iter().map(text).collect()
    }
}

/// Converts the bytes of a module. `directory` is the directory of the sample files, relative to
/// the source text.
pub fn convert(bytes: &[u8], directory: &Path) -> Result<Converted, read::Error> {
    let mut module = read::read(bytes)?;
    let mut problems = Problems::default();
    module_problems(&module, &mut problems);
    let (order, entries) = read_order(&mut module, &mut problems);
    let sounds = sounds::convert(&module, directory, &mut problems);
    let converter = Converter {
        module: &module,
        sounds: &sounds,
        entries: &entries,
    };
    let (mut patterns, order) = play(&converter, &order, &mut problems);
    for (index, rows) in &mut patterns {
        fit_rows(*index, rows, &mut problems);
    }

    let song = Song {
        title: module.title.replace('"', "'"),
        tempo: module.tempo.max(MIN_TEMPO),
        speed: module.speed.max(1),
        patterns: tracks(&patterns, &sounds),
        samples: sounds.samples,
        instruments: sounds.instruments,
        order,
    };
    if song
        .patterns
        .iter()
        .all(|pattern| pattern.tracks.is_empty())
    {
        problems.add(
            "the module has no samples that a pattern uses, so the text has no tracks",
            "module",
        );
    }
    if let Err(error) = it::write(&song, &sounds.audio) {
        problems.add(
            &format!("the text does not compile, because {error}"),
            "module",
        );
    }
    let source = print::print(&song, &module.message);
    if let Err(errors) = parse::parse(&source) {
        let parse::Error { line, reason, .. } = errors.first;
        problems.add(
            &format!("the text has an error in line {line}: {reason}"),
            "module",
        );
    }
    let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    for (sample, audio) in song.samples.iter().zip(&sounds.audio) {
        if files.iter().any(|(path, _)| *path == sample.path) {
            continue;
        }
        match wav::write(audio) {
            Some(bytes) => files.push((sample.path.clone(), bytes)),
            None => problems.add("the sample is too long for a WAV file", &sample.name),
        }
    }
    Ok(Converted {
        source,
        files,
        problems: problems.texts(),
    })
}

/// Finds the settings of the full module that have no equivalent.
fn module_problems(module: &Module, problems: &mut Problems) {
    let uses = |letters: &str| {
        let cells = module.patterns.iter().flat_map(|p| p.rows.iter().flatten());
        let mut effects = cells.filter_map(|cell| {
            let column = || cell.volume.and_then(cells::column_letter);
            let effect = cell
                .effect
                .and_then(|(command, parameter)| Effect::new(command, parameter));
            effect.map(Effect::letter).or_else(column)
        });
        effects.any(|letter| letters.contains(letter))
    };
    let found = [
        (
            module.mix_volume != it::MIX_VOLUME,
            "the module has a different mixing volume, so the full song is louder or quieter",
        ),
        (
            module.separation != it::SEPARATION,
            "the module has a smaller distance between the left and the right side",
        ),
        (
            !module.has_linear_slides && uses("EFGHLU"),
            "the module has Amiga slides, but the language has linear slides. The slides and the vibrato have a different size",
        ),
        (
            module.has_old_effects && uses("HKORU"),
            "the module has the old effects of Impulse Tracker. The vibrato and the sample offset are different",
        ),
        (
            module.has_macros && uses("Z"),
            "the module has its own macros for the effect `Z`. In the text, `Z` changes the filter",
        ),
        (
            module.speed == 0 || module.tempo < MIN_TEMPO,
            "the start value of the speed or the tempo is too small. The text has the minimum",
        ),
    ];
    for (_, reason) in found.iter().filter(|(is_found, _)| *is_found) {
        problems.add(reason, "module");
    }
}

/// Gives the patterns in the order, and the new entry for each entry of the module.
fn read_order(module: &mut Module, problems: &mut Problems) -> (Vec<usize>, Vec<u8>) {
    if module.patterns.is_empty() {
        module.patterns.push(read::Pattern::empty());
    }
    let mut order = Vec::new();
    let mut entries = Vec::new();
    let end = module.order.iter().position(|&entry| entry == ORDER_END);
    let (played, rest) = module.order.split_at(end.unwrap_or(module.order.len()));
    for &entry in played {
        entries.push(order.len().min(MAX_ORDER) as u8);
        // A player also ignores an entry with a pattern that is not in the module.
        if entry != ORDER_SKIP && usize::from(entry) < module.patterns.len() {
            order.push(usize::from(entry));
        }
    }
    if rest.iter().any(|&entry| entry < ORDER_SKIP) {
        problems.add(
            "the order has more entries after its end. The text does not contain them",
            "module",
        );
    }
    if order.len() > MAX_ORDER {
        problems.add(
            "the order has more than 255 entries. The text has the first 255",
            "module",
        );
        order.truncate(MAX_ORDER);
    }
    if order.is_empty() {
        problems.add(
            "the order is empty. The text plays each pattern one time",
            "module",
        );
        order.extend(0..module.patterns.len().min(MAX_ORDER));
    }
    (order, entries)
}

/// Converts the patterns in the order of the song. If a pattern has different cells in a later
/// use, the result contains it again.
///
/// Each item has the number of the pattern in the module. The second result is the new order.
fn play(
    converter: &Converter,
    order: &[usize],
    problems: &mut Problems,
) -> (Vec<(usize, Rows)>, Vec<usize>) {
    let module = converter.module;
    let mut state = State::new(module.speed);
    let mut patterns: Vec<(usize, Rows)> = Vec::new();
    let mut new_order = Vec::new();
    for (entry, &index) in order.iter().enumerate() {
        let mut found = Problems::default();
        let mut rows = converter.pattern(index, &mut state, &mut found);
        if entry == 0 {
            write_settings(converter, order, &mut rows, &mut found);
        }
        let pattern = (index, rows);
        let position = patterns.iter().position(|other| *other == pattern);
        new_order.push(position.unwrap_or_else(|| {
            problems.extend(found);
            patterns.push(pattern);
            patterns.len() - 1
        }));
    }
    for index in 0..module.patterns.len() {
        if !order.contains(&index) {
            let mut state = State::new(module.speed);
            patterns.push((index, converter.pattern(index, &mut state, problems)));
        }
    }
    // The names of the patterns have the same sequence as in the module.
    let mut sequence: Vec<usize> = (0..patterns.len()).collect();
    sequence.sort_by_key(|&position| patterns[position].0);
    let order = new_order
        .into_iter()
        .filter_map(|position| sequence.iter().position(|&other| other == position))
        .collect();
    patterns.sort_by_key(|pattern| pattern.0);
    (patterns, order)
}

/// Writes the start values of the channels and of the song as effects in the first pattern.
fn write_settings(
    converter: &Converter,
    order: &[usize],
    rows: &mut Rows,
    problems: &mut Problems,
) {
    if rows.is_empty() {
        return;
    }
    let module = converter.module;
    let uses_channel_pan = channels_without_pan(converter, order);
    for (channel, settings) in module.channels.iter().enumerate() {
        let is_used = module
            .patterns
            .iter()
            .flat_map(|pattern| &pattern.rows)
            .any(|row| row[channel].note.is_some());
        if !is_used {
            continue;
        }
        let place = format!("channel {}", channel + 1);
        let volume = if settings.is_off { 0 } else { settings.volume };
        if settings.is_off {
            problems.add(
                "the channel is off. The text has the channel volume 0",
                &place,
            );
        }
        if volume != FULL_CHANNEL {
            if let Some(effect) = Effect::channel_volume(volume) {
                write_channel_effect(rows, channel, effect, &|_| false, problems);
            }
        }
        // The pan of a sample replaces the pan of the channel while the note plays.
        let has_pan = |cell: &ChannelCell| converter.sounds.has_pan(cell);
        let pan = match settings.pan {
            PAN_CENTER => None,
            _ if !uses_channel_pan[channel] => None,
            PAN_SURROUND => Effect::parse("S91"),
            pan => Effect::pan(pan.min(64).saturating_mul(4)),
        };
        if let Some(effect) = pan {
            write_channel_effect(rows, channel, effect, &has_pan, problems);
        }
    }
    if module.global_volume != FULL_SONG {
        let is_set = rows[0].iter().any(|cell| {
            let effect = cell.cell.effect;
            effect.is_some_and(|effect| effect.letter() == 'V')
        });
        if let Some(effect) = Effect::song_volume(module.global_volume).filter(|_| !is_set) {
            write_song_effect(rows, 0, effect, problems);
        }
    }
}

/// Finds the channels that play a note with a sample that has no pan.
///
/// A note can use the instrument number of a previous cell, so this function converts the full
/// song.
fn channels_without_pan(converter: &Converter, order: &[usize]) -> [bool; CHANNELS] {
    let mut state = State::new(converter.module.speed);
    let mut found = [false; CHANNELS];
    for &index in order {
        let rows = converter.pattern(index, &mut state, &mut Problems::default());
        for row in &rows {
            for (cell, found) in row.iter().zip(&mut found) {
                let is_note = matches!(cell.cell.event, Some(Event::Play(_)));
                *found |= is_note && !converter.sounds.has_pan(cell);
            }
        }
    }
    found
}

/// Writes the start value of a channel in the first free cell. `is_kept` tells if the effect must
/// not change a note.
fn write_channel_effect(
    rows: &mut Rows,
    channel: usize,
    effect: Effect,
    is_kept: &dyn Fn(&ChannelCell) -> bool,
    problems: &mut Problems,
) {
    let mut is_blocked = false;
    let mut is_late = false;
    let mut is_set = false;
    for row in rows.iter_mut() {
        let cell = &mut row[channel];
        if matches!(cell.cell.event, Some(Event::Play(_))) {
            is_blocked = is_kept(cell);
        }
        match cell.cell.effect {
            // The module sets the value before the text can set it.
            Some(other) if is_same_setting(other, effect) => is_set = true,
            None if !is_blocked => {
                cell.cell.effect = Some(effect);
                is_set = true;
            }
            _ => {}
        }
        if is_set {
            break;
        }
        is_late |= !is_blocked && matches!(cell.cell.event, Some(Event::Play(_)));
    }
    if is_late || !is_set {
        problems.add(
            "the first cells of the channel have effects, so the text sets the start value of the pan or the volume too late, or not at all",
            &format!("channel {}", channel + 1),
        );
    }
}

/// Tells if two effects set the volume or the pan of the channel.
fn is_same_setting(first: Effect, second: Effect) -> bool {
    let is_pan = |effect: Effect| {
        effect.letter() == 'X'
            || matches!(effect.parameter(), 0x80..=0x91 if effect.letter() == 'S')
    };
    first.letter() == second.letter() && !is_pan(first) || is_pan(first) && is_pan(second)
}

/// Writes an effect for the full song in a free cell of a row.
fn write_song_effect(rows: &mut Rows, row: usize, effect: Effect, problems: &mut Problems) {
    let is_used = |channel: usize| rows.iter().any(|row| !row[channel].is_empty());
    let mut channels: Vec<usize> = (0..CHANNELS)
        .filter(|&channel| rows[row][channel].cell.effect.is_none())
        .collect();
    channels.sort_by_key(|&channel| (!is_used(channel), !rows[row][channel].is_empty()));
    match channels.first() {
        Some(&channel) => rows[row][channel].cell.effect = Some(effect),
        None => problems.add(
            "the text needs one more effect in a row, but all cells have an effect",
            &format!("row {row}"),
        ),
    }
}

/// Changes the number of rows to the limits of the language.
fn fit_rows(index: usize, rows: &mut Rows, problems: &mut Problems) {
    let place = format!("pattern {index}");
    if rows.len() > MAX_ROWS {
        problems.add(
            "the pattern has more than 200 rows. The text has the first 200",
            &place,
        );
        rows.truncate(MAX_ROWS);
    }
    let count = rows.len();
    if count >= MIN_ROWS {
        return;
    }
    rows.resize(MIN_ROWS, [ChannelCell::default(); CHANNELS]);
    let Some(last) = count.checked_sub(1) else {
        problems.add(
            "the pattern has no rows. The text has a pattern with 32 rows",
            &place,
        );
        return;
    };
    let leaves = |cell: &ChannelCell| {
        let letter = cell.cell.effect.map(Effect::letter);
        matches!(letter, Some('B' | 'C'))
    };
    if rows[last].iter().any(leaves) {
        return;
    }
    if let Some(effect) = Effect::parse("C00") {
        write_song_effect(rows, last, effect, problems);
    }
}

/// Divides the channels into tracks with one sound.
fn tracks(patterns: &[(usize, Rows)], sounds: &Sounds) -> Vec<Pattern> {
    let source = |cell: &ChannelCell| cell.sound.and_then(|number| sounds.source(number));
    let sources: Vec<Vec<Source>> = (0..CHANNELS)
        .map(|channel| {
            let mut found = Vec::new();
            for row in patterns.iter().flat_map(|(_, rows)| rows) {
                found.extend(source(&row[channel]).filter(|source| !found.contains(source)));
            }
            found
        })
        .collect();
    // modc gives a free channel to a track without a number, if only this track has the sound.
    let is_numbered = |channel: usize| match sources[channel][..] {
        [source] => {
            sources
                .iter()
                .filter(|others| others.contains(&source))
                .count()
                > 1
        }
        _ => true,
    };
    let mut names: Vec<usize> = Vec::new();
    patterns
        .iter()
        .map(|(index, rows)| {
            let mut tracks: Vec<Track> = Vec::new();
            for channel in 0..CHANNELS {
                let first = rows.iter().find_map(|row| source(&row[channel]));
                let first = first
                    .or(sources[channel].first().copied())
                    .or(sounds.first());
                let Some(mut current) = first else {
                    continue;
                };
                let start = tracks.len();
                for (number, row) in rows.iter().enumerate() {
                    let cell = &row[channel];
                    if cell.is_empty() {
                        continue;
                    }
                    current = source(cell).unwrap_or(current);
                    let position = tracks[start..].iter().position(|t| t.source == current);
                    let position = position.map_or(tracks.len(), |position| start + position);
                    if position == tracks.len() {
                        tracks.push(Track {
                            source: current,
                            channel: is_numbered(channel).then_some(channel as u8 + 1),
                            cells: vec![Cell::default(); rows.len()],
                        });
                    }
                    tracks[position].cells[number] = cell.cell;
                }
            }
            let copy = names.iter().filter(|&other| other == index).count();
            names.push(*index);
            Pattern {
                name: match copy {
                    0 => format!("p{index}"),
                    copy => format!("p{index}-{}", copy + 1),
                },
                rows: rows.len(),
                tracks,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE_OFF: u8 = 255;
    const NOTE_CUT: u8 = 254;
    /// The flags for linear slides.
    const LINEAR: u8 = 9;
    const COMPATIBLE_GLIDE: u8 = 32;

    /// Row, channel, note, instrument, volume, and effect. 0 is no instrument.
    type Input = (usize, u8, Option<u8>, u8, Option<u8>, &'static str);

    /// An IT module that has its parts in the sequence of the fields.
    struct Raw {
        flags: u8,
        settings: [u8; 6],
        pans: [u8; 64],
        volumes: [u8; 64],
        order: Vec<u8>,
        message: &'static [u8],
        instruments: Vec<Vec<u8>>,
        /// The headers of the samples, and their audio.
        samples: Vec<(Vec<u8>, Vec<u8>)>,
        /// The rows and the cells.
        patterns: Vec<(u16, Vec<Input>)>,
    }

    impl Default for Raw {
        fn default() -> Raw {
            Raw {
                flags: LINEAR,
                settings: [128, 48, 6, 125, 128, 0],
                pans: [32; 64],
                volumes: [64; 64],
                order: vec![0, 255],
                message: b"",
                instruments: Vec::new(),
                samples: vec![sample("one", 64), sample("two", 20)],
                patterns: Vec::new(),
            }
        }
    }

    /// A sample with four frames of 16 bits.
    fn sample(name: &str, volume: u8) -> (Vec<u8>, Vec<u8>) {
        let mut header = vec![0; 80];
        header[..4].copy_from_slice(b"IMPS");
        header[17..20].copy_from_slice(&[64, 1 | 2, volume]);
        header[20..20 + name.len()].copy_from_slice(name.as_bytes());
        header[46] = 1;
        set(&mut header, 48, &[4, 0, 0, 8000]);
        (header, vec![1, 0, 2, 0, 3, 0, 4, 0])
    }

    /// Writes numbers of 32 bits.
    fn set(bytes: &mut [u8], offset: usize, numbers: &[u32]) {
        for (index, number) in numbers.iter().enumerate() {
            bytes[offset + 4 * index..][..4].copy_from_slice(&number.to_le_bytes());
        }
    }

    /// An instrument with one sample, no pan, no envelopes and no fade-out.
    fn instrument(name: &str, sample: u8) -> Vec<u8> {
        let mut bytes = vec![0; 554];
        bytes[..4].copy_from_slice(b"IMPI");
        bytes[24] = 128;
        bytes[25] = 0x80 | 32;
        bytes[32..32 + name.len()].copy_from_slice(name.as_bytes());
        for note in 0..120 {
            bytes[64 + 2 * usize::from(note)] = note;
            bytes[65 + 2 * usize::from(note)] = sample;
        }
        bytes
    }

    fn envelope(flags: u8, spans: [u8; 4], points: &[(i8, u16)]) -> Vec<u8> {
        let mut bytes = vec![flags, points.len() as u8];
        bytes.extend(spans);
        for (value, tick) in points {
            bytes.push(*value as u8);
            bytes.extend(tick.to_le_bytes());
        }
        bytes
    }

    impl Raw {
        fn cells(cells: &[Input]) -> Raw {
            Raw {
                patterns: vec![(32, cells.to_vec())],
                ..Raw::default()
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let mut out = b"IMPM".to_vec();
            out.extend(*b"Title\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x04\x10");
            let flags = self.flags | if self.instruments.is_empty() { 0 } else { 4 };
            let counts = [
                self.order.len(),
                self.instruments.len(),
                self.samples.len(),
                self.patterns.len(),
                0x214,
                0x214,
                usize::from(flags),
                usize::from(!self.message.is_empty()),
            ];
            out.extend(
                counts
                    .iter()
                    .flat_map(|&count| (count as u16).to_le_bytes()),
            );
            out.extend(self.settings);
            let parts = self.instruments.len() + self.samples.len() + self.patterns.len();
            let message = 192 + self.order.len() + 4 * parts;
            out.extend((self.message.len() as u16).to_le_bytes());
            out.extend((message as u32).to_le_bytes());
            out.extend([0; 4]);
            out.extend(self.pans);
            out.extend(self.volumes);
            out.extend(&self.order);

            let mut data = self.message.to_vec();
            let mut offsets = Vec::new();
            for instrument in &self.instruments {
                offsets.push(message + data.len());
                data.extend(instrument);
            }
            for (header, audio) in &self.samples {
                let mut header = header.clone();
                set(&mut header, 72, &[(message + data.len()) as u32]);
                data.extend(audio);
                offsets.push(message + data.len());
                data.extend(header);
            }
            for (rows, cells) in &self.patterns {
                offsets.push(message + data.len());
                let cells = pattern(*rows, cells);
                data.extend((cells.len() as u16).to_le_bytes());
                data.extend(rows.to_le_bytes());
                data.extend([0; 4]);
                data.extend(cells);
            }
            out.extend(offsets.iter().flat_map(|&o| (o as u32).to_le_bytes()));
            out.extend(data);
            out
        }

        fn convert(&self) -> Converted {
            convert(&self.bytes(), Path::new("w")).unwrap()
        }
    }

    fn pattern(rows: u16, cells: &[Input]) -> Vec<u8> {
        let mut out = Vec::new();
        for row in 0..usize::from(rows) {
            for (_, channel, note, instrument, volume, effect) in
                cells.iter().filter(|cell| cell.0 == row)
            {
                let mut bytes = Vec::new();
                let mut mask = 0;
                let instrument = (*instrument > 0).then_some(*instrument);
                for (bit, value) in [(1, note), (2, &instrument), (4, volume)] {
                    if let Some(value) = value {
                        mask |= bit;
                        bytes.push(*value);
                    }
                }
                if !effect.is_empty() {
                    mask |= 8;
                    bytes.push(effect.as_bytes()[0] - b'A' + 1);
                    bytes.push(u8::from_str_radix(&effect[1..], 16).unwrap());
                }
                out.extend([0x80 | (channel + 1), mask]);
                out.extend(bytes);
            }
            out.push(0);
        }
        out
    }

    /// The cells of the tracks of a pattern, without the empty cells. A cell has its row.
    fn tracks(source: &str, pattern: &str) -> Vec<String> {
        let (song, _) = crate::parse::parse(source).unwrap();
        let pattern = song.patterns.iter().find(|p| p.name == pattern).unwrap();
        let start = source.find(&format!("pattern {} ", pattern.name)).unwrap();
        let headers = source[start..]
            .lines()
            .take_while(|line| *line != "}")
            .filter_map(|line| line.split_once(':').filter(|_| !line.starts_with("   ")));
        headers
            .map(|(header, _)| header.trim().to_string())
            .zip(&pattern.tracks)
            .map(|(header, track)| {
                let cells = track.cells.iter().enumerate();
                let cells = cells.filter(|(_, cell)| **cell != Cell::default());
                cells.fold(header, |text, (row, cell)| {
                    format!("{text} {row}={}", print::cell_text(cell))
                })
            })
            .collect()
    }

    #[test]
    fn converts_the_cells() {
        let c5 = Some(60);
        let cases: [(u8, &[Input], &[&str]); 21] = [
            // The sounds of a channel are different tracks.
            (
                0,
                &[
                    (0, 0, c5, 1, None, ""),
                    (4, 0, Some(64), 2, Some(30), "D04"),
                    (5, 0, None, 0, None, "D00"),
                ],
                &["one channel=1 0=C-5", "two channel=1 4=E-5:30/D04 5=D00"],
            ),
            // Two channels have the same sound.
            (
                0,
                &[(0, 0, c5, 1, None, ""), (0, 5, c5, 1, None, "")],
                &["one channel=1 0=C-5", "one channel=6 0=C-5"],
            ),
            (
                0,
                &[(0, 0, c5, 1, None, ""), (1, 0, Some(NOTE_CUT), 0, None, "")],
                &["one 0=C-5 1=^^"],
            ),
            // A sample has no release.
            (
                0,
                &[(0, 0, c5, 1, None, ""), (1, 0, Some(NOTE_OFF), 0, None, "")],
                &["one 0=C-5"],
            ),
            // The first note has no sound without a number.
            (
                0,
                &[(0, 0, c5, 0, None, ""), (1, 0, c5, 2, None, "")],
                &["two 1=C-5"],
            ),
            // A note without a number keeps the volume, and a number sets it.
            (
                0,
                &[
                    (0, 0, c5, 2, Some(9), ""),
                    (1, 0, c5, 0, None, ""),
                    (2, 0, None, 2, None, ""),
                    (3, 0, c5, 0, None, ""),
                ],
                &["two 0=C-5:9 1=C-5:9 2=:20 3=C-5"],
            ),
            // The slide changes the volume on 5 of the 6 ticks.
            (
                0,
                &[(0, 0, c5, 1, None, "D02"), (1, 0, c5, 0, None, "")],
                &["one 0=C-5/D02 1=C-5:54"],
            ),
            // A sample that is not in the module stops the note.
            (
                0,
                &[(0, 0, c5, 1, None, ""), (1, 0, c5, 9, None, "")],
                &["one 0=C-5 1=^^"],
            ),
            // The effects of the volume column.
            (
                0,
                &[
                    (0, 0, c5, 1, Some(67), ""),
                    (1, 0, None, 0, Some(77), ""),
                    (2, 0, None, 0, Some(87), ""),
                    (3, 0, None, 0, Some(97), ""),
                    (4, 0, None, 0, Some(95), ""),
                    (5, 0, None, 0, Some(107), ""),
                    (6, 0, None, 0, Some(117), ""),
                    (7, 0, None, 0, Some(128), ""),
                    (8, 0, None, 0, Some(192), ""),
                    (9, 0, None, 0, Some(196), ""),
                    (10, 0, None, 0, Some(207), ""),
                ],
                &["one 0=C-5/D2F 1=DF2 2=D20 3=D02 4=D02 5=E08 6=F08 7=X00 8=XFF 9=G08 10=H04"],
            ),
            // The slides of the volume column do not have an equivalent of the first `D00`.
            (
                0,
                &[
                    (0, 0, c5, 1, None, "D05"),
                    (1, 0, None, 0, Some(67), ""),
                    (2, 0, None, 0, None, "D00"),
                    (3, 0, None, 0, None, "D00"),
                ],
                &["one 0=C-5/D05 1=D2F 2=D05 3=D00"],
            ),
            // `G` has its own memory.
            (
                COMPATIBLE_GLIDE,
                &[
                    (0, 0, c5, 1, None, "E04"),
                    (1, 0, Some(64), 0, None, "G08"),
                    (2, 0, None, 0, None, "E00"),
                    (3, 0, None, 0, None, "G00"),
                ],
                &["one 0=C-5/E04 1=E-5/G08 2=E04 3=G08"],
            ),
            (
                0,
                &[
                    (0, 0, c5, 1, None, "E04"),
                    (1, 0, Some(64), 0, None, "G08"),
                    (2, 0, None, 0, None, "E00"),
                ],
                &["one 0=C-5/E04 1=E-5/G08 2=E00"],
            ),
            // The glide has no speed, so it does not change the pitch.
            (
                COMPATIBLE_GLIDE,
                &[
                    (0, 0, c5, 1, None, "E04"),
                    (1, 0, Some(64), 0, None, "G00"),
                    (2, 0, Some(NOTE_CUT), 0, None, "G00"),
                ],
                &["one 0=C-5/E04 2=^^"],
            ),
            // A glide to a different sample.
            (
                0,
                &[(0, 0, c5, 1, None, ""), (1, 0, Some(64), 2, None, "G08")],
                &["one channel=1 0=C-5", "two channel=1 1=E-5/G08"],
            ),
            (
                COMPATIBLE_GLIDE,
                &[
                    (0, 0, c5, 1, Some(7), ""),
                    (1, 0, Some(64), 2, None, "G08"),
                    (2, 0, c5, 0, None, ""),
                ],
                &["one 0=C-5:7 1=E-5/G08 2=C-5"],
            ),
            // The number changes the sound of the note.
            (
                0,
                &[(0, 0, c5, 1, None, ""), (1, 0, None, 2, None, "")],
                &["one channel=1 0=C-5", "two channel=1 1=C-5"],
            ),
            (0, &[(0, 0, c5, 1, Some(80), "H44")], &["one 0=C-5/H44"]),
            (0, &[(0, 0, c5, 1, None, "[01")], &["one 0=C-5"]),
            // An effect before the first note.
            (
                0,
                &[(0, 3, None, 0, None, "A05"), (2, 3, c5, 2, None, "")],
                &["two 0=A05 2=C-5"],
            ),
            // An effect on a channel without notes.
            (
                0,
                &[(0, 0, c5, 1, None, ""), (0, 7, None, 0, None, "T90")],
                &["one 0=C-5", "one channel=8 0=T90"],
            ),
            (
                0,
                &[(0, 0, c5, 1, None, ""), (0, 7, None, 0, None, "V40")],
                &["one 0=C-5", "one channel=8 0=V40"],
            ),
        ];
        for (flags, cells, expected) in cases {
            let mut raw = Raw::cells(cells);
            raw.flags |= flags;
            assert_eq!(tracks(&raw.convert().source, "p0"), expected, "{cells:?}");
        }
    }

    #[test]
    fn writes_the_settings_of_the_channels() {
        let c5 = Some(60);
        let panned = |sample: usize| {
            move |raw: &mut Raw| {
                raw.pans[0] = 10;
                raw.samples[sample].0[47] = 0x80 | 5;
            }
        };
        type Change<'a> = &'a dyn Fn(&mut Raw);
        let cases: [(Change, &[Input], &[&str]); 9] = [
            (
                &|raw| raw.pans[0] = 10,
                &[(0, 0, c5, 1, None, "")],
                &["one 0=C-5/X28"],
            ),
            (
                &|raw| raw.pans[0] = 64,
                &[(1, 0, c5, 1, None, "")],
                &["one 0=XFF 1=C-5"],
            ),
            (
                &|raw| raw.pans[0] = 100,
                &[(0, 0, c5, 1, None, "")],
                &["one 0=C-5/S91"],
            ),
            (
                &|raw| raw.volumes[0] = 30,
                &[(0, 0, c5, 1, None, "")],
                &["one 0=C-5/M1E"],
            ),
            (
                &|raw| raw.pans[0] |= 0x80,
                &[(0, 0, c5, 1, None, "")],
                &["one 0=C-5/M00"],
            ),
            (
                &|raw| raw.settings[0] = 100,
                &[(0, 0, c5, 1, None, "D01")],
                &["one 0=C-5/D01", "one channel=2 0=V64"],
            ),
            // The module sets the pan before the first note.
            (
                &|raw| raw.pans[0] = 10,
                &[(0, 0, None, 0, None, "X99"), (2, 0, c5, 1, None, "")],
                &["one 0=X99 2=C-5"],
            ),
            // All the notes have the pan of the sample.
            (&panned(0), &[(0, 0, c5, 1, None, "")], &["one 0=C-5"]),
            // The pan of the channel must not change the first note.
            (
                &panned(0),
                &[(0, 0, c5, 1, None, ""), (2, 0, c5, 2, None, "")],
                &["one channel=1 0=C-5", "two channel=1 2=C-5/X28"],
            ),
        ];
        for (change, cells, expected) in cases {
            let mut raw = Raw::cells(cells);
            change(&mut raw);
            assert_eq!(tracks(&raw.convert().source, "p0"), expected, "{cells:?}");
        }
    }

    #[test]
    fn writes_a_pattern_again_if_its_cells_are_different() {
        let note = |number| vec![(0, 0, Some(60), number, None, "")];
        let raw = Raw {
            patterns: vec![(32, note(1)), (32, note(2)), (32, note(0)), (32, note(1))],
            order: vec![0, 254, 2, 1, 2, 200, 0, 2, 255, 3],
            ..Raw::default()
        };
        let converted = raw.convert();
        let source = &converted.source;
        assert!(
            source.ends_with("\norder p0 p2 p1 p2-2 p0 p2\n"),
            "{source}"
        );
        assert_eq!(tracks(source, "p2"), ["one channel=1 0=C-5"]);
        assert_eq!(tracks(source, "p2-2"), ["two channel=1 0=C-5"]);
        assert_eq!(tracks(source, "p3"), ["one channel=1 0=C-5"]);
        assert_eq!(
            converted.problems,
            ["module: the order has more entries after its end. The text does not contain them"]
        );
    }

    #[test]
    fn a_jump_goes_to_the_new_entry() {
        let raw = Raw {
            patterns: vec![(32, vec![(0, 0, Some(60), 1, None, "B03")]), (32, vec![])],
            order: vec![0, 254, 1, 1, 255],
            ..Raw::default()
        };
        assert_eq!(tracks(&raw.convert().source, "p0"), ["one 0=C-5/B02"]);
    }

    #[test]
    fn changes_the_number_of_rows() {
        let c5 = Some(60);
        let cases: [(u16, &[Input], usize, &[&str]); 4] = [
            (16, &[(0, 0, c5, 1, None, "")], 32, &["one 0=C-5 15=C00"]),
            (
                16,
                &[(15, 0, c5, 1, None, "D01")],
                32,
                &["one 15=C-5/D01", "one channel=2 15=C00"],
            ),
            (16, &[(15, 0, c5, 1, None, "B00")], 32, &["one 15=C-5/B00"]),
            (
                220,
                &[(199, 0, c5, 1, None, ""), (200, 0, c5, 1, None, "")],
                200,
                &["one 199=C-5"],
            ),
        ];
        for (rows, cells, expected_rows, expected) in cases {
            let raw = Raw {
                patterns: vec![(rows, cells.to_vec())],
                ..Raw::default()
            };
            let source = raw.convert().source;
            assert!(
                source.contains(&format!("pattern p0 rows={expected_rows} {{")),
                "{source}"
            );
            assert_eq!(tracks(&source, "p0"), expected);
        }
    }

    /// The lines of the source text that declare sounds.
    fn sounds(source: &str) -> Vec<&str> {
        let is_sound = |line: &&str| line.starts_with("sample ") || line.starts_with("instrument ");
        source.lines().filter(is_sound).collect()
    }

    #[test]
    fn converts_the_samples() {
        let mut raw = Raw::cells(&[(0, 0, Some(60), 1, None, "")]);
        raw.message = b"First\rSecond";
        raw.samples = vec![
            sample("Bass \"loud\" [1]", 40),
            sample("", 64),
            sample("Bass (loud) 1", 64),
            sample("ping pong", 64),
            sample("all", 64),
        ];
        raw.samples[0].0[47] = 0x80 | 12;
        raw.samples[1].0[17] = 32;
        raw.samples[2].0[18] |= 0x10;
        set(&mut raw.samples[2].0, 52, &[1, 3]);
        raw.samples[3].0[18] |= 0x10 | 0x40;
        set(&mut raw.samples[3].0, 52, &[1, 4]);
        raw.samples[4].0[18] |= 0x10;
        set(&mut raw.samples[4].0, 52, &[0, 4]);
        let converted = raw.convert();
        assert!(converted
            .source
            .starts_with("// First\n// Second\n\nsong \"Title\"\n"));
        assert_eq!(
            sounds(&converted.source),
            [
                r#"sample Bass-loud-1 "w/01-Bass-loud-1.wav" volume=40 pan=12"#,
                r#"sample sample2 "w/02-sample2.wav""#,
                r#"sample Bass-loud-1-2 "w/03-Bass-loud-1-2.wav" loop=1..3"#,
                r#"sample ping-pong "w/04-ping-pong.wav" loop=1..6"#,
                r#"sample all "w/05-all.wav" loop=all"#,
            ]
        );
        let audio: Vec<wav::Audio> = converted
            .files
            .iter()
            .map(|(_, bytes)| wav::read(bytes).unwrap())
            .collect();
        assert_eq!(audio[0].rate, 8000);
        assert_eq!(audio[0].frames, [1, 2, 3, 4]);
        // Half of the volume.
        assert_eq!(audio[1].frames, [1, 1, 2, 2]);
        // The player plays the last frame of the loop two times.
        assert_eq!(audio[3].frames, [1, 2, 3, 4, 4, 3]);
        assert_eq!(converted.problems, [""; 0]);
    }

    #[test]
    fn converts_the_instruments() {
        let c5 = Some(60);
        let mut raw = Raw::cells(&[
            (0, 0, c5, 1, None, ""),
            (1, 0, c5, 2, None, ""),
            (2, 0, c5, 3, None, ""),
            (3, 0, c5, 4, None, ""),
            (4, 0, Some(NOTE_OFF), 0, None, ""),
        ]);
        let mut full = instrument("Full", 1);
        full[17..20].copy_from_slice(&[2, 1, 2]);
        full[20] = 30;
        full[24] = 100;
        full[26..28].copy_from_slice(&[7, 8]);
        full[58..60].copy_from_slice(&[0x80 | 90, 0x80 | 3]);
        let volumes = envelope(1 | 4, [0, 0, 1, 1], &[(0, 0), (64, 8), (0, 20)]);
        full[304..304 + volumes.len()].copy_from_slice(&volumes);
        let pans = envelope(1 | 2, [0, 1, 0, 0], &[(-32, 0), (32, 8)]);
        full[386..386 + pans.len()].copy_from_slice(&pans);
        let filter = envelope(1 | 0x80, [0; 4], &[(32, 0), (-32, 8)]);
        full[468..468 + filter.len()].copy_from_slice(&filter);
        // An octave higher, and a different sample for the high notes.
        let mut split = instrument("Split", 1);
        for note in 0..108 {
            split[64 + 2 * note] = note as u8 + 12;
        }
        for note in 72..120 {
            split[64 + 2 * note] = note as u8;
            split[65 + 2 * note] = 2;
        }
        let mut panned = instrument("Pan", 2);
        panned[25] = 50;
        raw.instruments = vec![full, split, panned, instrument("Plain", 1)];
        let converted = raw.convert();
        assert_eq!(
            sounds(&converted.source),
            [
                r#"sample one "w/01-one.wav""#,
                r#"sample one-2 "w/01-one.wav" root=C-4"#,
                r#"sample two "w/02-two.wav" volume=20"#,
                r#"sample two-2 "w/02-two.wav" volume=20 pan=50"#,
                "instrument Full one volume=50 volume-envelope=0:0,8:64:sustain,20:0 pan-envelope=0:-32:loop,8:32:loop filter-envelope=0:64,8:0 cutoff=90 resonance=3 fade=30 new-note=release duplicate=note duplicate-action=fade volume-swing=7 pan-swing=8",
                "instrument Split one-2:..B-5 two:C-6.. fade=0",
            ]
        );
        assert_eq!(converted.files.len(), 2);
        assert_eq!(
            tracks(&converted.source, "p0"),
            [
                "Full channel=1 0=C-5",
                "Split channel=1 1=C-5",
                "two-2 channel=1 2=C-5",
                "one channel=1 3=C-5"
            ]
        );
        assert_eq!(converted.problems, [""; 0]);
    }

    #[test]
    fn an_instrument_keeps_its_filter_effects() {
        for (effect, expected) in [
            ("Z20", "instrument"),
            ("S71", "instrument"),
            ("H44", "sample"),
        ] {
            let mut raw = Raw::cells(&[(0, 0, Some(60), 1, None, effect)]);
            raw.instruments = vec![instrument("i", 1)];
            let source = raw.convert().source;
            assert!(
                sounds(&source).last().unwrap().starts_with(expected),
                "{source}"
            );
        }
    }

    #[test]
    fn corrects_the_envelopes() {
        type Case = (u8, [u8; 4], &'static [(i8, u16)], &'static str);
        let cases: [Case; 6] = [
            (1, [0; 4], &[(64, 0)], "0:64,1:64"),
            (1, [0; 4], &[(64, 5), (0, 5), (9, 7)], "0:64,5:0,7:9"),
            (1, [0; 4], &[(100, 0), (-5, 9)], "0:64,9:0"),
            (
                3,
                [1, 1, 0, 0],
                &[(64, 0), (20, 9), (0, 12)],
                "0:64,9:20:loop,10:20:loop",
            ),
            (7, [0, 0, 1, 1], &[(64, 0), (20, 9)], "0:64,9:20:sustain"),
            // The sustain is at a point that does not exist.
            (5, [0, 0, 7, 7], &[(64, 0), (20, 9)], "0:64,9:20"),
        ];
        for (flags, spans, points, expected) in cases {
            let mut raw = Raw::cells(&[(0, 0, Some(60), 1, None, "")]);
            let mut bytes = instrument("i", 1);
            let envelope = envelope(flags, spans, points);
            bytes[304..304 + envelope.len()].copy_from_slice(&envelope);
            raw.instruments = vec![bytes];
            let source = raw.convert().source;
            let expected = format!("instrument i one volume-envelope={expected} fade=0");
            assert_eq!(sounds(&source).last(), Some(&expected.as_str()));
        }
    }

    #[test]
    fn reports_the_parts_without_an_equivalent() {
        let c5 = Some(60);
        let note: &[Input] = &[(0, 0, c5, 1, None, "")];
        type Change<'a> = &'a dyn Fn(&mut Raw);
        let cases: [(Change, &[Input], &str); 19] = [
            (
                &|raw| raw.settings[1] = 100,
                note,
                "module: the module has a different mixing volume",
            ),
            (
                &|raw| raw.settings[4] = 64,
                note,
                "module: the module has a smaller distance",
            ),
            (
                &|raw| raw.flags = 1,
                &[(0, 0, c5, 1, None, "E04")],
                "module: the module has Amiga slides",
            ),
            (
                &|raw| raw.flags = 1,
                &[(0, 0, c5, 1, Some(107), "")],
                "module: the module has Amiga slides",
            ),
            (
                &|raw| raw.flags |= 16,
                &[(0, 0, c5, 1, None, "H44")],
                "module: the module has the old effects",
            ),
            (
                &|raw| raw.settings[3] = 20,
                note,
                "module: the start value of the speed or the tempo",
            ),
            (
                &|raw| raw.pans[0] |= 0x80,
                note,
                "channel 1: the channel is off",
            ),
            (
                &|raw| raw.order = vec![255],
                note,
                "module: the order is empty",
            ),
            (
                &|raw| set(&mut raw.samples[0].0, 48, &[1 << 20]),
                note,
                "sample 1: the module does not contain all the audio",
            ),
            (
                &|raw| raw.samples[0].0[18] |= 4,
                note,
                "sample 1: the sample is stereo",
            ),
            (
                &|raw| set(&mut raw.samples[1].0, 76, &[0x0505]),
                note,
                "sample 2: the language has no automatic vibrato",
            ),
            (
                &|raw| {
                    raw.samples[1].0[18] |= 0x20;
                    set(&mut raw.samples[1].0, 64, &[1, 3]);
                },
                note,
                "sample 2: the language has no loop that ends at the release",
            ),
            (
                &|_| {},
                &[(0, 0, c5, 1, None, ""), (3, 0, None, 2, None, "")],
                "pattern 0, row 3, channel 1: a cell has only an instrument number",
            ),
            (
                &|_| {},
                &[(4, 2, c5, 1, Some(97), "H44")],
                "pattern 0, row 4, channel 3: a cell has two effects",
            ),
            (
                &|_| {},
                &[(4, 2, c5, 1, None, "[11")],
                "pattern 0, row 4, channel 3: an effect is an extension",
            ),
            (
                &|_| {},
                &[(0, 0, c5, 1, None, "Q92"), (3, 0, c5, 0, None, "")],
                "pattern 0, row 3, channel 1: a note without an instrument number keeps the volume",
            ),
            (
                &|raw| raw.pans[0] = 0,
                &[(0, 0, c5, 1, None, "D01")],
                "channel 1: the first cells of the channel have effects",
            ),
            (
                &|raw| {
                    raw.instruments = vec![instrument("i", 1)];
                    raw.instruments[0][20] = 9;
                },
                &[(0, 0, c5, 1, None, ""), (2, 0, Some(200), 0, None, "")],
                "pattern 0, row 2, channel 1: the language has no cell for a fade-out",
            ),
            (
                &|raw| {
                    raw.instruments = vec![instrument("i", 1)];
                    raw.instruments[0][18] = 1;
                },
                &[(0, 0, c5, 1, None, ""), (2, 0, c5, 0, None, "")],
                "pattern 0, row 2, channel 1: the instrument has a check for duplicate notes",
            ),
        ];
        for (change, cells, expected) in cases {
            let mut raw = Raw::cells(cells);
            change(&mut raw);
            let problems = raw.convert().problems;
            assert!(
                matches!(&problems[..], [problem] if problem.starts_with(expected)),
                "{expected}: {problems:?}"
            );
        }
        assert_eq!(Raw::cells(note).convert().problems, [""; 0]);
    }

    #[test]
    fn counts_the_same_problems() {
        let cells = [
            (0, 0, Some(60), 1, None, "[01"),
            (1, 0, None, 0, None, "[02"),
        ];
        assert_eq!(
            Raw::cells(&cells).convert().problems,
            ["pattern 0, row 0, channel 1: an effect is an extension of a different tracker. The text does not contain it. This is the first of 2"]
        );
    }

    #[test]
    fn refuses_files_that_are_not_modules() {
        let module = Raw::cells(&[(0, 0, Some(60), 1, None, "")]).bytes();
        let mut old = module.clone();
        old[34] = 1;
        old[42..44].copy_from_slice(&[0, 1]);
        let cases = [
            (&b"Extended Module: "[..], read::Error::NotIt),
            (b"", read::Error::NotIt),
            (&module[..100], read::Error::Truncated),
            (&old, read::Error::OldInstruments),
        ];
        for (bytes, expected) in cases {
            assert_eq!(convert(bytes, Path::new("")).unwrap_err(), expected);
        }
    }

    #[test]
    fn a_damaged_module_does_not_stop_the_program() {
        let mut raw = Raw::cells(&[(0, 0, Some(60), 1, Some(70), "G04")]);
        raw.instruments = vec![instrument("i", 1)];
        let module = raw.bytes();
        for length in 0..module.len() {
            let _ = convert(&module[..length], Path::new(""));
        }
        for index in 0..module.len() {
            for value in [0, 1, 127, 255] {
                let mut module = module.clone();
                module[index] = value;
                let _ = convert(&module, Path::new(""));
            }
        }
    }

    #[test]
    fn an_envelope_with_all_points_stays_in_the_limit() {
        let points: Vec<(i8, u16)> = (0..25).map(|tick| (30, tick)).collect();
        // The spans, the mark at the last point, and the number of problems.
        let cases = [
            ([24, 24, 0, 0], "24:30", 1),
            ([0, 24, 0, 0], "24:30:loop", 0),
            ([24, 24, 24, 24], "24:30:sustain", 1),
        ];
        for (spans, expected, count) in cases {
            let mut raw = Raw::cells(&[(0, 0, Some(60), 1, None, "")]);
            let mut bytes = instrument("i", 1);
            let flags = if spans[2] > 0 { 7 } else { 3 };
            let envelope = envelope(flags, spans, &points);
            bytes[304..304 + envelope.len()].copy_from_slice(&envelope);
            raw.instruments = vec![bytes];
            let converted = raw.convert();
            assert!(
                converted.source.contains(&format!(",{expected} fade=0\n")),
                "{}",
                converted.source
            );
            assert!(crate::parse::parse(&converted.source).is_ok(), "{spans:?}");
            assert_eq!(converted.problems.len(), count, "{:?}", converted.problems);
        }
    }

    #[test]
    fn names_have_one_line() {
        let mut raw = Raw::cells(&[(0, 0, Some(60), 1, Some(97), "H44")]);
        raw.instruments = vec![instrument("a\rb", 1)];
        raw.instruments[0][60] = 1;
        raw.samples = vec![sample("c\rd", 64)];
        let mut module = raw.bytes();
        module[4..15].copy_from_slice(b"Hello\rWorld");
        let converted = convert(&module, Path::new("w")).unwrap();
        assert!(
            converted.source.starts_with("song \"Hello World\"\n"),
            "{}",
            converted.source
        );
        assert!(converted.problems[0].starts_with("instrument `a b`: "));
        assert!(converted.problems.iter().all(|text| !text.contains('\n')));
    }

    #[test]
    fn a_note_without_a_number_uses_the_pan_of_the_channel() {
        let c5 = Some(60);
        let mut raw = Raw::cells(&[(0, 0, None, 2, None, ""), (1, 0, c5, 0, None, "")]);
        raw.pans[0] = 10;
        assert_eq!(tracks(&raw.convert().source, "p0"), ["two 0=X28 1=C-5"]);

        // Only the high notes have a sample without a pan.
        let mut split = instrument("i", 1);
        for note in 72..120 {
            split[65 + 2 * note] = 2;
        }
        let high = (2, 0, Some(72), 0, None, "");
        let mut raw = Raw {
            instruments: vec![split],
            ..Raw::cells(&[(0, 0, c5, 1, None, ""), high])
        };
        raw.pans[0] = 10;
        raw.samples[0].0[47] = 0x80 | 5;
        assert_eq!(
            tracks(&raw.convert().source, "p0"),
            ["i 0=C-5 2=C-6:64/X28"]
        );

        // The first pattern has no cell for the pan, because the pan must not change its note.
        raw.patterns = vec![(32, vec![(0, 0, c5, 1, None, "")]), (32, vec![high])];
        raw.order = vec![0, 1, 255];
        let problems = raw.convert().problems;
        assert!(
            matches!(&problems[..], [problem] if problem.starts_with("channel 1: the first cells")),
            "{problems:?}"
        );
    }
}
