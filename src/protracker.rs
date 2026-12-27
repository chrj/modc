//! A writer for ProTracker (MOD) modules.
//!
//! A module has 4 channels, 31 samples with 8 bits and 3 octaves. If a part of the song has no
//! equivalent, the writer reports an error.

mod cells;

use cells::{Cell, Sound, Track, Tuning, NEXT_PATTERN, SPEED_OR_TEMPO};

use crate::flow;
use crate::module::{
    self, assign_channels, c5_speed, check_limit, loop_range, text, Problem, Refusal, Voice,
};
use crate::parse::{Places, Position};
use crate::song::{self, Instrument, Level, Pattern, Sample, Song};
use crate::wav::Audio;

const FORMAT: &str = "MOD";
const CHANNELS: usize = 4;
const MAX_SAMPLES: usize = 31;
const MAX_PATTERNS: usize = 64;
const ORDER_SIZE: usize = 128;
const ROWS: usize = 64;
const MAX_SPEED: u8 = 31;
const MIN_TEMPO: u8 = 32;
/// The length of a sample is a 16-bit number of words.
const MAX_FRAMES: usize = 65535 * 2;
/// A player ignores a loop of one word.
const MIN_LOOP: u32 = 4;

/// A module does not contain its speed and its tempo. A player starts with these values.
const START_SPEED: u8 = 6;
const START_TEMPO: u8 = 125;

const TAG: &[u8; 4] = b"M.K.";
/// The tag of newer versions of ProTracker. Some players think that a simple module with the other
/// tag is from NoiseTracker. This program ignores the row number of a pattern break.
const NEW_TAG: &[u8; 4] = b"M!K!";
/// The old position of the restart. Most programs write this value.
const RESTART: u8 = 127;

/// The playback rate of the period 428 on a PAL Amiga.
const BASE_RATE: f64 = 7_093_789.2 / 856.0;

/// Makes the bytes of a MOD module. `audio` has one item for each sample of the song.
///
/// If `is_strict` is true, an effect with a different sound in MOD is an error.
pub fn write(
    song: &Song,
    places: &Places,
    audio: &[Audio],
    is_strict: bool,
) -> Result<Vec<u8>, Refusal> {
    let problems = module::numbered_tracks(FORMAT, song, places);
    if !problems.is_empty() {
        return Err(Refusal::Unsupported(problems));
    }
    let voices = assign_channels(&song.patterns);
    check_limit(FORMAT, "channels", voices.len(), CHANNELS)?;
    check_limit(FORMAT, "samples", song.samples.len(), MAX_SAMPLES)?;
    check_limit(FORMAT, "patterns", song.patterns.len(), MAX_PATTERNS)?;
    let order = order(song);
    check_limit(FORMAT, "entries in the order", order.len(), ORDER_SIZE)?;

    let mut problems = Vec::new();
    let mut samples = Vec::new();
    for (index, (sample, audio)) in song.samples.iter().zip(audio).enumerate() {
        let (converted, reasons) = convert(sample, audio)?;
        let at = places.samples[index];
        problems.extend(reasons.into_iter().map(|reason| Problem { at, reason }));
        samples.push(converted);
    }
    for (instrument, &at) in song.instruments.iter().zip(&places.instruments) {
        let reasons = missing_options(instrument);
        problems.extend(reasons.into_iter().map(|reason| Problem { at, reason }));
    }

    let sounds: Vec<Sound> = samples.iter().map(|sample| sample.sound).collect();
    let steps = flow::steps(song);
    let mut patterns = vec![[[Cell::default(); CHANNELS]; ROWS]; song.patterns.len()];
    for (channel, &voice) in voices.iter().enumerate() {
        let Voice::Automatic { source, .. } = voice else {
            continue;
        };
        let mut track = Track::new(song, source, &sounds, is_strict);
        problems.extend(flow::translate(
            song,
            places,
            &steps,
            voice,
            |state, _, cell| track.next(state, cell),
            |index, row, cell| {
                // `end_pattern` reports a pattern with more rows.
                if let Some(cells) = patterns[index].get_mut(row) {
                    cells[channel] = cell;
                }
            },
        ));
    }
    for (index, pattern) in song.patterns.iter().enumerate() {
        problems.extend(flow::mixed_rows(
            FORMAT,
            pattern,
            &voices,
            &places.cells[index],
        ));
        problems.extend(repeated_jumps(pattern, &places.cells[index]));
        if let Err(reason) = end_pattern(&mut patterns[index], pattern.rows) {
            let at = places.patterns[index];
            problems.push(Problem { at, reason });
        }
    }
    let first = song
        .order
        .first()
        .and_then(|&index| patterns.get_mut(index));
    if let Some([row, ..]) = first {
        for reason in start(song, row) {
            let at = places.song;
            problems.push(Problem { at, reason });
        }
    }
    if !problems.is_empty() {
        problems.sort();
        // The notes of a chord and the echo of a note have the same position.
        problems.dedup();
        return Err(Refusal::Unsupported(problems));
    }

    let mut out = text::<20>(&song.title).to_vec();
    for index in 0..MAX_SAMPLES {
        out.extend(samples.get(index).map_or(EMPTY_SAMPLE, Converted::header));
    }
    out.extend([song.order.len() as u8, RESTART]);
    let mut table = [0; ORDER_SIZE];
    for (slot, index) in table.iter_mut().zip(order) {
        *slot = index as u8;
    }
    out.extend(table);
    let cells = patterns.iter().flatten().flatten();
    let has_row_number = cells.clone().any(|cell| cell.goes_to_row());
    out.extend(if has_row_number { NEW_TAG } else { TAG });
    out.extend(cells.flat_map(|cell| cell.bytes()));
    out.extend(
        samples
            .iter()
            .flat_map(|sample| &sample.frames)
            .map(|&frame| frame as u8),
    );
    Ok(out)
}

/// Finds the effects that have a different sound in MOD.
pub fn differences(song: &Song, places: &Places) -> Vec<Problem> {
    module::differences(FORMAT, song, places, cells::difference)
}

/// The entries of the order.
///
/// A player finds the number of patterns from the largest value in the table. If the song does not
/// play the last pattern, the table has this pattern after the end of the song.
fn order(song: &Song) -> Vec<usize> {
    let mut order = song.order.clone();
    let last = song.patterns.len().saturating_sub(1);
    if !order.contains(&last) {
        order.push(last);
    }
    order
}

/// Finds the rows that `SE` repeats and that also go to a different pattern.
fn repeated_jumps(pattern: &Pattern, places: &[Vec<Position>]) -> Vec<Problem> {
    let effect = |track: &song::Track, row: usize| {
        let effect = track.cells[row].effect?;
        Some((effect.letter(), effect.parameter()))
    };
    let leaves = |row: usize| {
        let mut effects = pattern.tracks.iter().map(|track| effect(track, row));
        effects.any(|effect| matches!(effect, Some(('B' | 'C', _))))
    };
    let mut problems = Vec::new();
    for (track, places) in pattern.tracks.iter().zip(places) {
        let rows = (0..pattern.rows)
            .filter(|&row| matches!(effect(track, row), Some(('S', 0xE1..=0xEF))) && leaves(row));
        problems.extend(rows.map(|row| Problem {
            at: places[row],
            reason: "in MOD, a row that `SE` repeats cannot have `B` or `C`, because the song then goes to a wrong row. Write `SE` in a different row".to_string(),
        }));
    }
    problems
}

/// Each pattern of a module has 64 rows. A shorter pattern gets an effect in its last row that
/// goes to the next pattern.
fn end_pattern(cells: &mut [[Cell; CHANNELS]; ROWS], rows: usize) -> Result<(), String> {
    if rows == ROWS {
        return Ok(());
    }
    let Some(last) = cells.get_mut(rows - 1).filter(|_| rows < ROWS) else {
        return Err(format!("the pattern has {rows} rows, but the limit in MOD is {ROWS}. Divide it into two patterns"));
    };
    if last.iter().any(|cell| cell.leaves_pattern()) {
        return Ok(());
    }
    if last.iter().any(|cell| cell.is_loop() || cell.repeats_row()) {
        return Err(format!("in MOD, a pattern with less than {ROWS} rows cannot have `SE` or the end of a loop in its last row. Write {ROWS} rows"));
    }
    let free = last.iter_mut().find(|cell| !cell.has_effect());
    let cell = free.ok_or_else(|| format!("a pattern in MOD has {ROWS} rows. To stop after {rows} rows, the last row must have a cell without an effect and without a volume. Remove an effect from the last row, or write {ROWS} rows"))?;
    cell.effect = NEXT_PATTERN;
    Ok(())
}

/// Writes the speed and the tempo of the song in its first row, and gives the reasons that this
/// is not possible.
fn start(song: &Song, row: &mut [Cell; CHANNELS]) -> Vec<String> {
    let mut reasons = Vec::new();
    let values = [
        ("speed", 'A', song.speed, START_SPEED, 1..=MAX_SPEED),
        ("tempo", 'T', song.tempo, START_TEMPO, MIN_TEMPO..=u8::MAX),
    ];
    for (name, letter, value, default, range) in values {
        let is_set = |cell: &Cell| cell.effect == SPEED_OR_TEMPO && range.contains(&cell.parameter);
        if value == default || row.iter().any(is_set) {
            continue;
        }
        if !range.contains(&value) {
            reasons.push(format!(
                "the limit of the {name} in MOD is {}, but the song has the {name} {value}",
                range.end()
            ));
            continue;
        }
        // If the first pattern plays again, the effect also applies again.
        if has_effect(song, letter) {
            reasons.push(format!("a MOD module has no start value for the {name}, and this song changes the {name} later. Write `{letter}{value:02X}` in the first row of the song"));
            continue;
        }
        let Some(cell) = row.iter_mut().find(|cell| !cell.has_effect()) else {
            reasons.push(format!("a MOD module has no start value for the {name}. To set the {name} {value}, the first row of the song must have a cell without an effect and without a volume. Remove an effect or a volume from the first row"));
            continue;
        };
        (cell.effect, cell.parameter) = (SPEED_OR_TEMPO, value);
    }
    reasons
}

/// Tells if a cell of the song has an effect that sets a value.
fn has_effect(song: &Song, letter: char) -> bool {
    song.patterns
        .iter()
        .flat_map(|pattern| &pattern.tracks)
        .flat_map(|track| &track.cells)
        .filter_map(|cell| cell.effect)
        .any(|effect| effect.letter() == letter && effect.parameter() > 0)
}

/// Finds the options of an instrument that MOD does not have. An instrument without options only
/// selects a sample for each note.
fn missing_options(instrument: &Instrument) -> Vec<String> {
    let mut reasons = module::missing_options(FORMAT, instrument);
    let options = [
        ("volume", instrument.volume != Level::MAX),
        ("volume-envelope", instrument.volume_envelope.is_some()),
        ("pan-envelope", instrument.pan_envelope.is_some()),
    ];
    reasons.extend(options.into_iter().filter(|(_, is_used)| *is_used).map(|(option, _)| {
        format!("MOD has no equivalent for the option `{option}`. Remove it, or write an XM or IT module")
    }));
    reasons
}

const EMPTY_SAMPLE: [u8; 30] = {
    let mut header = [0; 30];
    // A sample without a loop has a loop of one word.
    header[29] = 1;
    header
};

/// A sample of the module.
struct Converted {
    name: String,
    volume: u8,
    sound: Sound,
    frames: Vec<i8>,
    /// The first frame of the loop, and the number of its frames.
    looping: (usize, usize),
}

/// Makes the 8-bit sample, and gives the reasons that MOD cannot contain it.
fn convert(sample: &Sample, audio: &Audio) -> Result<(Converted, Vec<String>), module::Error> {
    let mut reasons = Vec::new();
    if sample.pan.is_some() {
        reasons.push(
            "a MOD module has no pan. Remove the option `pan`, or write an XM or IT module"
                .to_string(),
        );
    }
    let looping = loop_range(sample, audio)?;
    // The frames after the loop do not play.
    let end = looping.map_or(audio.frames.len(), |(_, end)| end as usize);
    let mut frames: Vec<i8> = audio.frames[..end]
        .iter()
        .map(|&frame| to_8_bits(frame))
        .collect();
    let length = frames.len();
    let looping = match looping {
        None => {
            // The Amiga repeats one word after the end of a sample. Thus the last word is silent.
            frames.resize(length.next_multiple_of(2) + 2, 0);
            (frames.len() - 2, 2)
        }
        Some((start, end)) => {
            let (even_start, even_end) = (start.next_multiple_of(2), end - end % 2);
            if even_end < even_start + MIN_LOOP {
                reasons.push(format!(
                    "the loop is too short for MOD. Use a loop with {MIN_LOOP} frames or more"
                ));
            } else if (start, end) != (even_start, even_end) {
                reasons.push(format!("in MOD, a loop must start and end at an even frame, but this loop is {start}..{end}. Use `loop={even_start}..{even_end}`"));
            }
            (start as usize, end.saturating_sub(start) as usize)
        }
    };
    if frames.len() > MAX_FRAMES {
        reasons.push(format!("the sample has {length} frames, but the limit in MOD is {}. Use a shorter sample or a lower sample rate", MAX_FRAMES - 2));
    }
    let converted = Converted {
        name: sample.name.clone(),
        volume: sample.volume.value(),
        sound: Sound {
            tuning: tuning(c5_speed(sample, audio.rate)),
            frames: length,
        },
        frames,
        looping,
    };
    Ok((converted, reasons))
}

/// Rounds a frame to 8 bits.
fn to_8_bits(frame: i16) -> i8 {
    let value = (i32::from(frame) + 128) >> 8;
    value.min(i32::from(i8::MAX)) as i8
}

/// Gives the transposition for the playback rate of `C-5`, in steps of 1/8 semitone.
fn tuning(rate: u32) -> Tuning {
    let eighths = ((f64::from(rate) / BASE_RATE).log2() * 12.0 * 8.0).round() as i32;
    let semitones = (eighths + 4).div_euclid(8);
    Tuning {
        semitones,
        fine: (eighths - semitones * 8) as i8,
    }
}

impl Converted {
    fn header(&self) -> [u8; 30] {
        let words = |frames: usize| ((frames / 2) as u16).to_be_bytes();
        let mut out = [0; 30];
        out[..22].copy_from_slice(&text::<22>(&self.name));
        out[22..24].copy_from_slice(&words(self.frames.len()));
        out[24] = self.sound.tuning.fine as u8 & 0xF;
        out[25] = self.volume;
        out[26..28].copy_from_slice(&words(self.looping.0));
        out[28..].copy_from_slice(&words(self.looping.1));
        out
    }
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

    fn compile(source: &str, audio: &[Audio]) -> Result<Vec<u8>, Refusal> {
        let (song, places) = parse::parse(source).unwrap();
        write(&song, &places, audio, false)
    }

    fn problems(source: &str, frames: usize) -> Vec<String> {
        let samples = source.matches("sample ").count();
        match compile(source, &vec![audio(8287, &vec![0; frames]); samples]) {
            Err(Refusal::Unsupported(problems)) => problems
                .iter()
                .map(|Problem { at, reason }| format!("{}:{}: {reason}", at.line, at.column))
                .collect(),
            other => panic!("{source}\n{other:?}"),
        }
    }

    /// A song with one track of the sample `s`.
    fn song(header: &str, rows: usize, track: &str) -> String {
        format!(
            "song \"T\" {header}\nsample s \"s\"\npattern p rows={rows} {{\n{track}\n}}\norder p"
        )
    }

    /// The effect and the parameter of each channel in a row of the first pattern.
    fn effects(bytes: &[u8], row: usize) -> [(u8, u8); 4] {
        let row = &bytes[1084 + row * 16..][..16];
        std::array::from_fn(|channel| (row[channel * 4 + 2] & 0xF, row[channel * 4 + 3]))
    }

    #[test]
    fn writes_each_part() {
        let source = concat!(
            "song \"Tiny\"\n",
            "sample a \"a\" volume=40 loop=2..6\n",
            "sample b \"b\"\n",
            "pattern p rows=64 {\na: C-5/A05 .*63\nb: . C-4 .*62\n}\n",
            "pattern unused rows=64 {\na: .*64\n}\n",
            "order p*2\n",
        );
        let samples = [
            audio(8287, &[0, 256, -256, 127, 128, 32767, 9, 9]),
            audio(16574, &[-32768, 512, 0]),
        ];
        let bytes = compile(source, &samples).unwrap();
        assert_eq!(&bytes[..5], b"Tiny\0");
        // The name, the length in words, the tuning, the volume and the loop.
        assert_eq!(&bytes[20..22], b"a\0");
        assert_eq!(&bytes[42..50], [0, 3, 0, 40, 0, 1, 0, 2]);
        // An odd length gets a silent frame, and the last word is silent.
        assert_eq!(&bytes[72..80], [0, 3, 0, 64, 0, 2, 0, 1]);
        assert_eq!(&bytes[102..110], [0, 0, 0, 0, 0, 0, 0, 1]);
        // The order has 2 entries. After its end, it has the pattern that does not play.
        assert_eq!(&bytes[950..956], [2, 127, 0, 0, 1, 0]);
        assert_eq!(&bytes[1080..1084], b"M.K.");
        assert_eq!(&bytes[1084..1092], [1, 0xAC, 0x1F, 5, 0, 0, 0, 0]);
        // The sample `b` has a transposition of one octave.
        assert_eq!(&bytes[1104..1108], [1, 0xAC, 0x20, 0]);
        let frames = &bytes[1084 + 2 * 1024..];
        assert_eq!(frames, [0, 1, 255, 0, 1, 127, 128, 2, 0, 0, 0, 0]);
    }

    #[test]
    fn calculates_the_transposition() {
        let cases = [
            (8287, 0, 0),
            (16574, 12, 0),
            (4144, -12, 0),
            (22050, 17, 0),
            (8363, 0, 1),
            (8000, -1, 3),
        ];
        for (rate, semitones, fine) in cases {
            assert_eq!(tuning(rate), Tuning { semitones, fine }, "{rate}");
        }
    }

    #[test]
    fn writes_the_start_speed_and_the_end_of_a_short_pattern() {
        let compile = |source: &str| compile(source, &[audio(8287, &[0; 9])]).unwrap();
        let bytes = compile(&song("speed=3 tempo=140", 40, "s: x:9 .*38 x:9"));
        assert_eq!(effects(&bytes, 0), [(12, 9), (15, 3), (15, 140), (0, 0)]);
        assert_eq!(effects(&bytes, 39), [(12, 9), (13, 0), (0, 0), (0, 0)]);

        // The song has its own effects.
        let bytes = compile(&song("speed=3", 40, "s: A04 .*38 B00"));
        assert_eq!(effects(&bytes, 0), [(15, 4), (0, 0), (0, 0), (0, 0)]);
        assert_eq!(effects(&bytes, 39), [(11, 0), (0, 0), (0, 0), (0, 0)]);
    }

    #[test]
    fn selects_the_tag_for_a_jump_to_a_row() {
        let cases = [("s: C00 .*63", b"M.K."), ("s: C04 .*63", b"M!K!")];
        for (track, tag) in cases {
            let bytes = compile(&song("", 64, track), &[audio(8287, &[0; 9])]).unwrap();
            assert_eq!(&bytes[1080..1084], tag, "{track}");
        }
    }

    #[test]
    fn a_slide_continues_in_the_next_pattern() {
        let source = |rows: usize| {
            let first = format!("s: C-5 E08 E00*{rows} .*{}", 62 - rows);
            format!(
                "song \"T\"\nsample s \"s\" loop=0..8\npattern a rows=64 {{\n{first}\n}}\npattern b rows=64 {{\ns: E08 .*63\n}}\norder a b"
            )
        };
        let bytes = compile(&source(2), &[audio(8287, &[0; 8])]).unwrap();
        let second = &bytes[1024..];
        assert_eq!(effects(&bytes, 1)[0], (2, 13));
        // The slide starts 7.5 semitones below `C-5`, where the steps of the period are larger.
        assert_eq!(effects(second, 0)[0], (2, 21));
        let problems = problems(&source(3), 8);
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(
            problems[0].starts_with("7:4: the slide leaves the range of MOD"),
            "{problems:#?}"
        );
    }

    #[test]
    fn a_loop_starts_at_the_start_in_its_own_track() {
        let cases = [
            "s: :10 .*2 ^^ SB0 C-5 . SB2 .*56",
            "s: SB0 .*4 SB1 .*58\ns: . SB0 . SB1 .*60",
        ];
        for track in cases {
            let result = compile(&song("", 64, track), &[audio(8287, &[0; 8])]);
            assert!(result.is_ok(), "{track}: {result:?}");
        }
    }

    #[test]
    fn reports_parts_without_an_equivalent() {
        let full = "s: x:9 .*38 x:9\n".repeat(4);
        let cases = [
            (song("speed=40", 64, "s: x .*63"), "1:1: the limit of the speed in MOD is 31"),
            (song("speed=3", 64, "s: x . A04 .*61"), "1:1: a MOD module has no start value for the speed, and this song changes"),
            (song("tempo=99", 64, &"s: x:9 .*63\n".repeat(4)), "1:1: a MOD module has no start value for the tempo. To set"),
            (song("", 65, "s: x .*64"), "3:1: the pattern has 65 rows"),
            (song("", 40, &full), "3:1: a pattern in MOD has 64 rows"),
            (song("", 40, "s: SB0 .*38 SB2"), "3:1: in MOD, a pattern with less than 64 rows"),
            (song("", 64, "s: . C00 .*62\ns: . SE1 .*62"), "5:6: in MOD, a row that `SE` repeats"),
            (song("", 64, "s: x .*63").replace("\"s\"", "\"s\" pan=9"), "2:1: a MOD module has no pan"),
            (song("", 64, "s: x .*63").replace("\"s\"", "\"s\" loop=all"), "2:1: in MOD, a loop must start and end at an even frame, but this loop is 0..9. Use `loop=0..8`"),
            (song("", 64, "s: x .*63").replace("\"s\"", "\"s\" loop=3..6"), "2:1: the loop is too short"),
            (song("", 64, "i: x .*63").replace("pattern", "instrument i s volume=9\npattern"), "3:1: MOD has no equivalent for the option `volume`"),
            (song("", 64, "i: x .*63").replace("pattern", "instrument i s volume-envelope=0:9,5:0\npattern"), "3:1: MOD has no equivalent for the option `volume-envelope`"),
            (song("", 64, "i: x .*63").replace("pattern", "instrument i s cutoff=9\npattern"), "3:1: MOD has no equivalent for the option `cutoff`"),
        ];
        for (source, expected) in cases {
            let problems = problems(&source, 9);
            assert_eq!(problems.len(), 1, "{source}\n{problems:#?}");
            assert!(problems[0].starts_with(expected), "{problems:#?}");
        }
        let long = problems(&song("", 64, "s: x .*63"), 131_069);
        assert!(long[0]
            .starts_with("2:1: the sample has 131069 frames, but the limit in MOD is 131068"));
    }

    #[test]
    fn reports_limits() {
        let samples: String = (0..32).map(|n| format!("sample s{n} \"s\"\n")).collect();
        let cases = [
            (
                song("", 64, &"s: x .*63\n".repeat(5)),
                1,
                "the song uses 5 channels, but the MOD format has a limit of 4",
            ),
            (
                song("", 64, "s1: x .*63").replace("sample s \"s\"\n", &samples),
                32,
                "the song uses 32 samples, but the MOD format has a limit of 31",
            ),
            (
                song("", 64, "s: x .*63").replace("order p", "order p*129"),
                1,
                "the song uses 129 entries in the order, but the MOD format has a limit of 128",
            ),
        ];
        for (source, count, expected) in cases {
            let Err(Refusal::Module(error)) = compile(&source, &vec![audio(8287, &[0; 8]); count])
            else {
                panic!("{source}");
            };
            assert_eq!(error.to_string(), expected);
        }
    }
}
