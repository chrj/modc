//! A writer for Impulse Tracker (IT) modules.
//!
//! The module uses 16-bit samples without compression, and linear slides. It uses instrument mode
//! if the song has an instrument, and sample mode if not.

use std::fmt;

use crate::song::{
    Cell, DuplicateAction, DuplicateCheck, Duplicates, Envelope, Event, Instrument, Level, Loop,
    NewNote, Note, Pattern, Sample, Song, Source, Span, Tone, Zone,
};
use crate::wav::Audio;

const MAX_CHANNELS: usize = 64;
const MAX_SAMPLES: usize = 99;
const MAX_INSTRUMENTS: usize = 99;
const MAX_PATTERNS: usize = 200;

const TRACKER_VERSION: u16 = 0x0214;
const FLAG_STEREO: u16 = 1;
const FLAG_INSTRUMENTS: u16 = 4;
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

const INSTRUMENT_PAN_OFF: u8 = 128;
const FILTER_ON: u8 = 128;
const MIDI_OFF: u8 = 255;
const ENVELOPE_ON: u8 = 1;
const ENVELOPE_LOOP: u8 = 2;
const ENVELOPE_SUSTAIN: u8 = 4;
const ENVELOPE_FILTER: u8 = 128;

const NOTE_CUT: u8 = 254;
const NOTE_RELEASE: u8 = 255;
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

/// A voice of the song: a sound, and which of its tracks in a pattern this is.
///
/// Each voice has the same channel in all patterns.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Voice {
    pub source: Source,
    copy: usize,
}

/// Makes the bytes of an IT module. `audio` has one item for each sample of the song.
pub fn write(song: &Song, audio: &[Audio]) -> Result<Vec<u8>, Error> {
    let voices = assign_channels(&song.patterns);
    check_limit("channels", voices.len(), MAX_CHANNELS)?;
    check_limit("samples", song.samples.len(), MAX_SAMPLES)?;
    check_limit("patterns", song.patterns.len(), MAX_PATTERNS)?;
    let sounds = number_sounds(song, &voices);
    let instruments = if song.instruments.is_empty() {
        Vec::new()
    } else {
        check_limit("instruments", sounds.len(), MAX_INSTRUMENTS)?;
        sounds
            .iter()
            .map(|&sound| instrument(song, sound))
            .collect()
    };

    let patterns = song
        .patterns
        .iter()
        .map(|pattern| pack_pattern(pattern, &voices, &sounds))
        .collect::<Result<Vec<_>, _>>()?;

    let mut out = header(song, voices.len(), instruments.len());
    out.extend(song.order.iter().map(|&index| index as u8));
    out.push(ORDER_END);

    let first_instrument =
        out.len() + 4 * (instruments.len() + song.samples.len() + patterns.len());
    let first_sample = first_instrument + INSTRUMENT_SIZE * instruments.len();
    let first_pattern = first_sample + SAMPLE_HEADER_SIZE * song.samples.len();
    let first_data = first_pattern + patterns.iter().map(Vec::len).sum::<usize>();

    for index in 0..instruments.len() {
        out.extend(offset(first_instrument + INSTRUMENT_SIZE * index)?);
    }
    for index in 0..song.samples.len() {
        out.extend(offset(first_sample + SAMPLE_HEADER_SIZE * index)?);
    }
    let mut position = first_pattern;
    for pattern in &patterns {
        out.extend(offset(position)?);
        position += pattern.len();
    }
    out.extend(instruments.into_iter().flatten());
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

/// The sounds of the song. The number of a sound in a pattern is its index here plus 1.
///
/// In instrument mode, a pattern contains only the numbers of instruments. Thus a sample that a
/// track uses is also in this list.
fn number_sounds(song: &Song, voices: &[Voice]) -> Vec<Source> {
    if song.instruments.is_empty() {
        return (0..song.samples.len()).map(Source::Sample).collect();
    }
    let mut sounds: Vec<Source> = (0..song.instruments.len())
        .map(Source::Instrument)
        .collect();
    for voice in voices {
        if !sounds.contains(&voice.source) {
            sounds.push(voice.source);
        }
    }
    sounds
}

pub fn pattern_voices(pattern: &Pattern) -> impl Iterator<Item = Voice> + '_ {
    pattern
        .tracks
        .iter()
        .enumerate()
        .map(|(index, track)| Voice {
            source: track.source,
            copy: pattern.tracks[..index]
                .iter()
                .filter(|earlier| earlier.source == track.source)
                .count(),
        })
}

fn header(song: &Song, channels: usize, instruments: usize) -> Vec<u8> {
    let mode = if instruments > 0 { FLAG_INSTRUMENTS } else { 0 };
    let mut out = b"IMPM".to_vec();
    out.extend(text::<26>(&song.title));
    // The row highlight: 4 rows for each beat, and 16 rows for each measure.
    out.extend([4, 16]);
    for count in [
        song.order.len() + 1,
        instruments,
        song.samples.len(),
        song.patterns.len(),
    ] {
        out.extend((count as u16).to_le_bytes());
    }
    for value in [
        TRACKER_VERSION,
        TRACKER_VERSION,
        FLAG_STEREO | mode | FLAG_LINEAR_SLIDES,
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

const INSTRUMENT_SIZE: usize = 554;

fn instrument(song: &Song, sound: Source) -> Vec<u8> {
    match sound {
        Source::Instrument(index) => instrument_header(&song.instruments[index]),
        // An instrument that sounds the same as its sample.
        Source::Sample(index) => instrument_header(&Instrument {
            name: song.samples[index].name.clone(),
            zones: vec![Zone::full(index)],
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
        }),
    }
}

fn instrument_header(instrument: &Instrument) -> Vec<u8> {
    let mut out = b"IMPI".to_vec();
    out.extend(text::<13>(&instrument.name));
    out.push(match instrument.new_note {
        NewNote::Cut => 0,
        NewNote::Continue => 1,
        NewNote::Release => 2,
        NewNote::Fade => 3,
    });
    out.extend(match instrument.duplicate_check {
        None => [0, 0],
        Some(DuplicateCheck { duplicates, action }) => [
            match duplicates {
                Duplicates::Note => 1,
                Duplicates::Sample => 2,
                Duplicates::Instrument => 3,
            },
            match action {
                DuplicateAction::Cut => 0,
                DuplicateAction::Release => 1,
                DuplicateAction::Fade => 2,
            },
        ],
    });
    out.extend(instrument.fade.to_le_bytes());
    // The pan does not change with the pitch, and the sample sets the pan.
    // The file contains 0 to 128 for the volumes 0 to 64.
    let volume = instrument.volume.value() * 2;
    out.extend([
        0,
        60,
        volume,
        PAN_CENTER | INSTRUMENT_PAN_OFF,
        instrument.volume_swing,
        instrument.pan_swing.value(),
    ]);
    out.extend(TRACKER_VERSION.to_le_bytes());
    // The number of samples and a reserved byte.
    out.extend([instrument.zones.len() as u8, 0]);
    out.extend(text::<26>(&instrument.name));
    for filter in [instrument.cutoff, instrument.resonance] {
        out.push(filter.map_or(0, |value| value | FILTER_ON));
    }
    out.extend([0, MIDI_OFF, MIDI_OFF, MIDI_OFF]);
    // Each note plays the sample of its zone at the pitch of the note. Sample 0 is silence.
    out.extend((Note::MIN.number()..=Note::MAX.number()).flat_map(|note| {
        let zone = instrument
            .zones
            .iter()
            .find(|zone| (zone.low.number()..=zone.high.number()).contains(&note));
        [note, zone.map_or(0, |zone| zone.sample as u8 + 1)]
    }));

    out.extend(envelope(instrument.volume_envelope.as_ref(), 0, 0));
    out.extend(envelope(instrument.pan_envelope.as_ref(), 0, 0));
    out.extend(match &instrument.tone {
        None => envelope(None, 0, 0),
        Some(Tone::Pitch(pitch)) => envelope(Some(pitch), 0, 0),
        // The file contains -32 to 32 for the levels 0 to 64.
        Some(Tone::Filter(filter)) => envelope(Some(filter), ENVELOPE_FILTER, -32),
    });
    out.resize(INSTRUMENT_SIZE, 0);
    out
}

/// `shift` is the difference between a value in the file and a value in the song.
fn envelope(envelope: Option<&Envelope>, flags: u8, shift: i8) -> [u8; 82] {
    let mut out = [0; 82];
    let Some(envelope) = envelope else {
        return out;
    };
    let part = |span: Option<Span>, flag| match span {
        Some(Span { first, last }) => (flag, [first, last]),
        None => (0, [0, 0]),
    };
    let (looping, loop_points) = part(envelope.looping, ENVELOPE_LOOP);
    let (sustain, sustain_points) = part(envelope.sustain, ENVELOPE_SUSTAIN);
    out[0] = ENVELOPE_ON | looping | sustain | flags;
    out[1] = envelope.points.len() as u8;
    out[2..4].copy_from_slice(&loop_points);
    out[4..6].copy_from_slice(&sustain_points);
    for (slot, point) in out[6..81]
        .as_chunks_mut::<3>()
        .0
        .iter_mut()
        .zip(&envelope.points)
    {
        let [low, high] = point.tick.to_le_bytes();
        *slot = [(point.value + shift) as u8, low, high];
    }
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

fn pack_pattern(pattern: &Pattern, voices: &[Voice], sounds: &[Source]) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    for row in 0..pattern.rows {
        for (track, voice) in pattern.tracks.iter().zip(pattern_voices(pattern)) {
            let channel = voices.iter().position(|v| *v == voice);
            let sound = sounds.iter().position(|sound| *sound == track.source);
            if let (Some(channel), Some(sound), Some(cell)) = (channel, sound, track.cells.get(row))
            {
                pack_cell(&mut data, channel, sound, cell);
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

fn pack_cell(out: &mut Vec<u8>, channel: usize, sound: usize, cell: &Cell) {
    let mut mask = 0;
    let mut data = Vec::new();
    match cell.event {
        Some(Event::Play(note)) => {
            mask |= MASK_NOTE | MASK_SAMPLE;
            data.extend([note.number(), sound as u8 + 1]);
        }
        Some(Event::Cut) => {
            mask |= MASK_NOTE;
            data.push(NOTE_CUT);
        }
        Some(Event::Release) => {
            mask |= MASK_NOTE;
            data.push(NOTE_RELEASE);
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
    use crate::parse;

    fn parse(source: &str) -> Result<Song, parse::Error> {
        parse::parse(source)
            .map(|(song, _)| song)
            .map_err(|errors| errors.first)
    }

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
    fn writes_the_check_for_duplicate_notes() {
        let cases = [
            ("new-note=continue", [1, 0, 0]),
            ("duplicate=note", [0, 1, 0]),
            ("duplicate=sample duplicate-action=cut", [0, 2, 0]),
            ("duplicate=instrument duplicate-action=release", [0, 3, 1]),
            ("duplicate-action=fade duplicate=note", [0, 1, 2]),
        ];
        for (options, expected) in cases {
            let song = parse(&format!(
                "song \"T\"\nsample a \"a\"\ninstrument i a {options}\npattern p rows=32 {{\ni: x .*31\n}}\norder p"
            ))
            .unwrap();
            let bytes = write(&song, &[audio(8000, 1)]).unwrap();
            let instrument = &bytes[u32_at(&bytes, 194)..];
            assert_eq!(&instrument[17..20], expected, "{options}");
        }
    }

    #[test]
    fn writes_instruments() {
        let song = parse(concat!(
            "song \"T\"\n",
            "sample unused \"u\"\n",
            "sample a \"a\"\n",
            "instrument pad a volume=20 volume-envelope=0:0,300:64:sustain,310:0 pan-envelope=0:-32:loop,9:32:loop ",
            "filter-envelope=0:64,5:0 fade=256 new-note=fade volume-swing=15 pan-swing=8 cutoff=90 resonance=40\n",
            "pattern p rows=32 {\n",
            "a: x .*31\n",
            "pad: x == .*30\n",
            "}\n",
            "order p\n",
        ))
        .unwrap();
        let bytes = write(&song, &[audio(8000, 1), audio(8000, 1)]).unwrap();

        // Two instruments (`pad` and `a`), two samples and one pattern in instrument mode.
        assert_eq!(&bytes[32..40], [2, 0, 2, 0, 2, 0, 1, 0]);
        assert_eq!(bytes[44], 13);

        let pad = &bytes[u32_at(&bytes, 194)..][..554];
        assert_eq!(&pad[..8], b"IMPIpad\0");
        assert_eq!(&pad[17..28], [3, 0, 0, 0, 1, 0, 60, 40, 160, 15, 8]);
        assert_eq!(pad[30], 1);
        assert_eq!(&pad[58..60], [218, 168]);
        assert_eq!(&pad[64..68], [0, 2, 1, 2]);
        assert_eq!(&pad[302..304], [119, 2]);
        assert_eq!(
            &pad[304..320],
            [5, 3, 0, 0, 1, 1, 0, 0, 0, 64, 44, 1, 0, 54, 1, 0]
        );
        assert_eq!(&pad[386..398], [3, 2, 0, 1, 0, 0, 224, 0, 0, 32, 9, 0]);
        assert_eq!(&pad[468..480], [129, 2, 0, 0, 0, 0, 32, 0, 0, 224, 5, 0]);

        let plain = &bytes[u32_at(&bytes, 198)..][..554];
        assert_eq!(&plain[..6], b"IMPIa\0");
        assert_eq!(&plain[17..22], [0; 5]);
        assert_eq!(&plain[24..28], [128, 160, 0, 0]);
        assert_eq!(&plain[58..60], [0, 0]);
        assert_eq!(&plain[64..66], [0, 2]);
        assert_eq!(plain[304..554], [0; 250]);

        assert_eq!(&bytes[u32_at(&bytes, 202)..][..10], b"IMPSunused");
        assert_eq!(&bytes[u32_at(&bytes, 206)..][..6], b"IMPSa\0");
        let pattern = &bytes[u32_at(&bytes, 210)..];
        assert_eq!(
            &pattern[8..21],
            [129, 3, 60, 2, 130, 3, 60, 1, 0, 130, 1, 255, 0]
        );
    }

    #[test]
    fn writes_the_sample_of_each_note() {
        let song = parse(concat!(
            "song \"T\"\nsample a \"a\"\nsample b \"b\"\n",
            "instrument i b:C#0..D-0 a:E-0..\n",
            "pattern p {\n}\norder p\n",
        ))
        .unwrap();
        let bytes = instrument(&song, Source::Instrument(0));
        assert_eq!(bytes[30], 2);
        assert_eq!(&bytes[64..74], [0, 0, 1, 2, 2, 2, 3, 0, 4, 1]);
        assert_eq!(&bytes[302..304], [119, 1]);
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
        let packed =
            pack_pattern(&song.patterns[1], &voices, &number_sounds(&song, &voices)).unwrap();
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
