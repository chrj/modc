//! A reader for Impulse Tracker (IT) modules.
//!
//! The result has the same parts as the file. The numbers of instruments and samples start at 1.

use std::fmt;

use super::compression::{decompress, Bits};

const HEADER_SIZE: usize = 192;
/// The first version with instruments of 554 bytes.
const NEW_INSTRUMENTS: u16 = 0x200;
const DEFAULT_RATE: u32 = 8363;
/// The value of `convert` for a compression that only ModPlug Tracker uses.
const ADPCM: u8 = 0xFF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotIt,
    Truncated,
    OldInstruments,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotIt => write!(
                f,
                "the file is not an IT module. Open it in OpenMPT and save it as an IT module"
            ),
            Error::Truncated => write!(
                f,
                "the module is not complete. Get a new copy of the file, or open it in OpenMPT and save it again"
            ),
            Error::OldInstruments => write!(
                f,
                "the module has the instrument format of Impulse Tracker 1. Open it in OpenMPT and save it again"
            ),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    pub title: String,
    pub message: String,
    pub has_instruments: bool,
    pub has_linear_slides: bool,
    pub has_old_effects: bool,
    /// `G` has its own memory.
    pub has_compatible_glide: bool,
    /// The module sets the results of the effect `Z`.
    pub has_macros: bool,
    /// 0 to 128.
    pub global_volume: u8,
    pub mix_volume: u8,
    pub separation: u8,
    pub speed: u8,
    pub tempo: u8,
    pub channels: Vec<Channel>,
    pub order: Vec<u8>,
    pub instruments: Vec<Instrument>,
    pub samples: Vec<Sample>,
    pub patterns: Vec<Pattern>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Channel {
    /// 0 to 64, or 100 for surround sound.
    pub pan: u8,
    pub is_off: bool,
    /// 0 to 64.
    pub volume: u8,
}

/// The sample and the pitch of a note of an instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub note: u8,
    /// 0 is no sample.
    pub sample: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instrument {
    pub name: String,
    pub new_note: u8,
    pub duplicate_check: u8,
    pub duplicate_action: u8,
    pub fade: u16,
    pub pitch_pan: i8,
    /// 0 to 128.
    pub global_volume: u8,
    pub pan: Option<u8>,
    pub volume_swing: u8,
    pub pan_swing: u8,
    pub cutoff: Option<u8>,
    pub resonance: Option<u8>,
    pub midi_channel: u8,
    /// One item for each of the 120 notes.
    pub keys: Vec<Key>,
    pub volume_envelope: Envelope,
    pub pan_envelope: Envelope,
    pub tone_envelope: Envelope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub is_on: bool,
    /// The envelope continues at its position when a new note starts.
    pub is_carried: bool,
    pub is_filter: bool,
    /// The ticks and the values.
    pub points: Vec<(u16, i8)>,
    pub looping: Option<(u8, u8)>,
    pub sustain: Option<(u8, u8)>,
}

/// A part of a sample that repeats. `end` is the first frame after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loop {
    pub start: u32,
    pub end: u32,
    /// The part plays forward and then backward.
    pub is_ping_pong: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub name: String,
    pub global_volume: u8,
    pub volume: u8,
    pub pan: Option<u8>,
    pub rate: u32,
    pub looping: Option<Loop>,
    pub sustain: Option<Loop>,
    pub has_vibrato: bool,
    pub is_stereo: bool,
    /// The module has less data than the length of the sample, or data that this reader does not
    /// know.
    pub is_damaged: bool,
    /// The audio. Stereo audio is mixed to mono.
    pub frames: Vec<i16>,
}

/// A cell of a pattern, with the values of the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cell {
    pub note: Option<u8>,
    pub instrument: Option<u8>,
    pub volume: Option<u8>,
    /// A command and its parameter. The command 0 is not in the list.
    pub effect: Option<(u8, u8)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    /// Each row has one cell for each channel.
    pub rows: Vec<Vec<Cell>>,
}

pub const CHANNELS: usize = 64;

/// The rows of a pattern that is not in the file.
const EMPTY_ROWS: usize = 64;
/// The largest number of rows that a tracker writes.
const MAX_ROWS: usize = 1024;

impl Pattern {
    pub fn empty() -> Pattern {
        Pattern {
            rows: vec![vec![Cell::default(); CHANNELS]; EMPTY_ROWS],
        }
    }
}

pub fn read(bytes: &[u8]) -> Result<Module, Error> {
    if !bytes.starts_with(b"IMPM") {
        return Err(Error::NotIt);
    }
    let counts = [32, 34, 36, 38].map(|offset| u16_at(bytes, offset).map(usize::from));
    let [orders, instruments, samples, patterns] = counts;
    let (orders, instruments, samples, patterns) = (orders?, instruments?, samples?, patterns?);
    let [compatible, flags, special] = [42, 44, 46].map(|offset| u16_at(bytes, offset));
    let (compatible, flags, special) = (compatible?, flags?, special?);
    if instruments > 0 && compatible < NEW_INSTRUMENTS {
        return Err(Error::OldInstruments);
    }

    let offsets = |first: usize, count: usize| -> Result<Vec<usize>, Error> {
        let start = HEADER_SIZE + orders + 4 * first;
        (0..count)
            .map(|index| u32_at(bytes, start + 4 * index).map(|offset| offset as usize))
            .collect()
    };
    let message = if special & 1 != 0 {
        let start = u32_at(bytes, 56)? as usize;
        let length = usize::from(u16_at(bytes, 54)?);
        // A message is not a part of the music, so its absence is not an error.
        let end = start.saturating_add(length).min(bytes.len());
        text(bytes.get(start..end).unwrap_or_default())
    } else {
        String::new()
    };
    let settings = slice(bytes, 48, 6)?;
    let pans = slice(bytes, 64, CHANNELS)?;
    let volumes = slice(bytes, 128, CHANNELS)?;
    Ok(Module {
        title: name(slice(bytes, 4, 26)?),
        message,
        has_instruments: flags & 4 != 0,
        has_linear_slides: flags & 8 != 0,
        has_old_effects: flags & 16 != 0,
        has_compatible_glide: flags & 32 != 0,
        has_macros: special & 8 != 0,
        global_volume: settings[0].min(128),
        mix_volume: settings[1],
        speed: settings[2],
        tempo: settings[3],
        separation: settings[4],
        channels: pans
            .iter()
            .zip(volumes)
            .map(|(&pan, &volume)| Channel {
                pan: pan & 0x7F,
                is_off: pan & 0x80 != 0,
                volume: volume.min(64),
            })
            .collect(),
        order: slice(bytes, HEADER_SIZE, orders)?.to_vec(),
        instruments: offsets(0, instruments)?
            .into_iter()
            .map(|offset| read_instrument(bytes, offset))
            .collect::<Result<_, _>>()?,
        samples: offsets(instruments, samples)?
            .into_iter()
            .map(|offset| read_sample(bytes, offset))
            .collect::<Result<_, _>>()?,
        patterns: offsets(instruments + samples, patterns)?
            .into_iter()
            .map(|offset| match offset {
                0 => Ok(Pattern::empty()),
                offset => read_pattern(bytes, offset),
            })
            .collect::<Result<_, _>>()?,
    })
}

fn read_instrument(bytes: &[u8], offset: usize) -> Result<Instrument, Error> {
    let header = slice(bytes, offset, 550)?;
    let is_set = |value: u8| (value & 0x80 != 0).then_some(value & 0x7F);
    Ok(Instrument {
        name: name(&header[32..58]),
        new_note: header[17],
        duplicate_check: header[18],
        duplicate_action: header[19],
        fade: u16_at(header, 20)?,
        pitch_pan: header[22] as i8,
        global_volume: header[24].min(128),
        // The highest bit switches this pan off.
        pan: (header[25] & 0x80 == 0).then_some(header[25].min(64)),
        volume_swing: header[26].min(100),
        pan_swing: header[27].min(64),
        cutoff: is_set(header[58]),
        resonance: is_set(header[59]),
        midi_channel: header[60],
        keys: header[64..304]
            .as_chunks()
            .0
            .iter()
            .map(|&[note, sample]| Key { note, sample })
            .collect(),
        volume_envelope: read_envelope(&header[304..386]),
        pan_envelope: read_envelope(&header[386..468]),
        tone_envelope: read_envelope(&header[468..550]),
    })
}

/// Reads an envelope of 82 bytes.
fn read_envelope(bytes: &[u8]) -> Envelope {
    let flags = bytes[0];
    let points: Vec<(u16, i8)> = bytes[6..81]
        .as_chunks()
        .0
        .iter()
        .take(usize::from(bytes[1]))
        .map(|&[value, low, high]| (u16::from_le_bytes([low, high]), value as i8))
        .collect();
    let span = |flag: u8, first: u8, last: u8| {
        let is_correct = first <= last && usize::from(last) < points.len();
        (flags & flag != 0 && is_correct).then_some((first, last))
    };
    Envelope {
        is_on: flags & 1 != 0 && !points.is_empty(),
        is_carried: flags & 8 != 0,
        is_filter: flags & 0x80 != 0,
        looping: span(2, bytes[2], bytes[3]),
        sustain: span(4, bytes[4], bytes[5]),
        points,
    }
}

fn read_sample(bytes: &[u8], offset: usize) -> Result<Sample, Error> {
    let header = slice(bytes, offset, 80)?;
    let (flags, convert) = (header[18], header[46]);
    let has_data = flags & 1 != 0;
    let length = if has_data { u32_at(header, 48)? } else { 0 };
    let is_stereo = flags & 4 != 0;
    let format = DataFormat {
        bits: if flags & 2 != 0 {
            Bits::Sixteen
        } else {
            Bits::Eight
        },
        is_compressed: flags & 8 != 0,
        convert,
    };
    let start = (u32_at(header, 72)? as usize).min(bytes.len());
    let data = &bytes[start..];
    let (mut frames, used) = format.read(data, length as usize);
    let mut is_damaged = frames.len() < length as usize;
    if is_stereo {
        // The right channel comes after the left channel.
        let (right, _) = format.read(&data[used..], length as usize);
        is_damaged |= right.len() < frames.len();
        for (left, right) in frames.iter_mut().zip(right) {
            *left = ((i32::from(*left) + i32::from(right)) / 2) as i16;
        }
    }
    let frame_count = frames.len() as u32;
    let span = |on: u8, ping_pong: u8, at: usize| -> Result<Option<Loop>, Error> {
        let (start, end) = (
            u32_at(header, at)?,
            u32_at(header, at + 4)?.min(frame_count),
        );
        Ok((flags & on != 0 && start < end).then_some(Loop {
            start,
            end,
            is_ping_pong: flags & ping_pong != 0,
        }))
    };
    let vibrato = &header[76..80];
    Ok(Sample {
        name: name(&header[20..46]),
        global_volume: header[17].min(64),
        volume: header[19].min(64),
        pan: (header[47] & 0x80 != 0).then_some((header[47] & 0x7F).min(64)),
        rate: match u32_at(header, 60)? {
            0 => DEFAULT_RATE,
            rate => rate,
        },
        looping: span(0x10, 0x40, 52)?,
        sustain: span(0x20, 0x80, 64)?,
        has_vibrato: vibrato[0] > 0 && vibrato[1] > 0,
        is_stereo,
        is_damaged,
        frames,
    })
}

struct DataFormat {
    bits: Bits,
    is_compressed: bool,
    convert: u8,
}

impl DataFormat {
    /// Reads `count` values. The second result is the number of bytes.
    fn read(&self, bytes: &[u8], count: usize) -> (Vec<i16>, usize) {
        if self.is_compressed {
            return decompress(bytes, count, self.bits, self.convert & 4 != 0);
        }
        if self.convert == ADPCM {
            return (Vec::new(), 0);
        }
        let is_big_endian = self.convert & 2 != 0;
        let mut values: Vec<i16> = match self.bits {
            Bits::Eight => {
                let bytes = bytes.iter().take(count);
                bytes.map(|&byte| i16::from(byte as i8) << 8).collect()
            }
            Bits::Sixteen => {
                let pairs = bytes.as_chunks().0.iter().take(count);
                pairs
                    .map(|&pair| {
                        if is_big_endian {
                            i16::from_be_bytes(pair)
                        } else {
                            i16::from_le_bytes(pair)
                        }
                    })
                    .collect()
            }
        };
        if self.convert & 4 != 0 {
            let mut sum = 0i16;
            for value in &mut values {
                sum = sum.wrapping_add(*value);
                *value = sum;
            }
        }
        if self.convert & 1 == 0 {
            for value in &mut values {
                *value = value.wrapping_add(i16::MIN);
            }
        }
        let size = if self.bits == Bits::Eight { 1 } else { 2 };
        let used = values.len() * size;
        (values, used)
    }
}

fn read_pattern(bytes: &[u8], offset: usize) -> Result<Pattern, Error> {
    let length = usize::from(u16_at(bytes, offset)?);
    let row_count = usize::from(u16_at(bytes, offset + 2)?).min(MAX_ROWS);
    let mut data = slice(bytes, offset + 8, length)?.iter().copied();
    let mut next = || data.next().ok_or(Error::Truncated);
    let mut masks = [0u8; CHANNELS];
    let mut last = [Cell::default(); CHANNELS];
    let mut rows = Vec::with_capacity(row_count);
    while rows.len() < row_count {
        let mut row = vec![Cell::default(); CHANNELS];
        loop {
            let marker = next()?;
            if marker == 0 {
                break;
            }
            let channel = usize::from((marker - 1) & 63);
            if marker & 0x80 != 0 {
                masks[channel] = next()?;
            }
            let mask = masks[channel];
            let last = &mut last[channel];
            if mask & 0x01 != 0 {
                last.note = Some(next()?);
            }
            if mask & 0x02 != 0 {
                last.instrument = Some(next()?);
            }
            if mask & 0x04 != 0 {
                last.volume = Some(next()?);
            }
            if mask & 0x08 != 0 {
                last.effect = Some((next()?, next()?));
            }
            // The high bits use the last value again.
            let has = |bit: u8| mask & (bit | bit << 4) != 0;
            row[channel] = Cell {
                note: last.note.filter(|_| has(0x01)),
                instrument: last.instrument.filter(|&number| has(0x02) && number > 0),
                volume: last.volume.filter(|_| has(0x04)),
                effect: last.effect.filter(|&(command, _)| has(0x08) && command > 0),
            };
        }
        rows.push(row);
    }
    Ok(Pattern { rows })
}

/// Text with one line.
fn name(bytes: &[u8]) -> String {
    text(bytes).replace('\n', " ")
}

/// Text that ends at the first zero byte. A character that is not ASCII is `?`.
fn text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take_while(|&&byte| byte != 0)
        .map(|&byte| match byte {
            b'\r' => '\n',
            b' '..=b'~' => char::from(byte),
            _ => '?',
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

fn slice(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], Error> {
    let end = offset.checked_add(length).ok_or(Error::Truncated)?;
    bytes.get(offset..end).ok_or(Error::Truncated)
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, Error> {
    match slice(bytes, offset, 2)? {
        &[a, b] => Ok(u16::from_le_bytes([a, b])),
        _ => Err(Error::Truncated),
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    match slice(bytes, offset, 4)? {
        &[a, b, c, d] => Ok(u32::from_le_bytes([a, b, c, d])),
        _ => Err(Error::Truncated),
    }
}
