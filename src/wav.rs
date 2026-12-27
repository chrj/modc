//! A reader for uncompressed WAV files.

use std::fmt;

const FORMAT_PCM: u16 = 1;
const FORMAT_FLOAT: u16 = 3;
const FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// Mono audio with 16 bits for each frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audio {
    pub rate: u32,
    pub frames: Vec<i16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotWav,
    Truncated,
    MissingChunk { id: &'static str },
    Unsupported { format: u16, bits: u16 },
    BadHeader,
    Empty,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotWav => write!(f, "the file is not a WAV file. Convert it to WAV"),
            Error::Truncated => write!(f, "the WAV file ends too soon. Export it again"),
            Error::MissingChunk { id } => {
                write!(f, "the WAV file has no `{id}` chunk. Export it again")
            }
            Error::Unsupported { format, bits } => write!(
                f,
                "the WAV format {format} with {bits} bits is not supported. Export it as 16-bit PCM"
            ),
            Error::BadHeader => write!(
                f,
                "the WAV header has a bad channel count or sample rate. Export it again"
            ),
            Error::Empty => write!(f, "the WAV file contains no audio"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy)]
enum Encoding {
    Unsigned8,
    Signed16,
    Signed24,
    Signed32,
    Float32,
}

impl Encoding {
    fn new(format: u16, bits: u16) -> Result<Encoding, Error> {
        match (format, bits) {
            (FORMAT_PCM, 8) => Ok(Encoding::Unsigned8),
            (FORMAT_PCM, 16) => Ok(Encoding::Signed16),
            (FORMAT_PCM, 24) => Ok(Encoding::Signed24),
            (FORMAT_PCM, 32) => Ok(Encoding::Signed32),
            (FORMAT_FLOAT, 32) => Ok(Encoding::Float32),
            _ => Err(Error::Unsupported { format, bits }),
        }
    }

    fn size(self) -> usize {
        match self {
            Encoding::Unsigned8 => 1,
            Encoding::Signed16 => 2,
            Encoding::Signed24 => 3,
            Encoding::Signed32 | Encoding::Float32 => 4,
        }
    }

    /// Converts one value to the 16-bit range.
    fn decode(self, bytes: &[u8]) -> i64 {
        match (self, bytes) {
            (Encoding::Unsigned8, &[a]) => (i64::from(a) - 128) * 256,
            (Encoding::Signed16, &[a, b])
            | (Encoding::Signed24, &[_, a, b])
            | (Encoding::Signed32, &[_, _, a, b]) => i64::from(i16::from_le_bytes([a, b])),
            (Encoding::Float32, &[a, b, c, d]) => {
                (f32::from_le_bytes([a, b, c, d]).clamp(-1.0, 1.0) * 32767.0) as i64
            }
            _ => 0,
        }
    }
}

/// Reads a WAV file. If there is more than one channel, the result is their average.
pub fn read(bytes: &[u8]) -> Result<Audio, Error> {
    let is_wav = bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE");
    if !is_wav {
        return Err(Error::NotWav);
    }

    let format = find_chunk(bytes, b"fmt ")?.ok_or(Error::MissingChunk { id: "fmt " })?;
    let data = find_chunk(bytes, b"data")?.ok_or(Error::MissingChunk { id: "data" })?;

    let channels = usize::from(u16_at(format, 2)?);
    let rate = u32_at(format, 4)?;
    let code = match u16_at(format, 0)? {
        FORMAT_EXTENSIBLE => u16_at(format, 24)?,
        code => code,
    };
    let encoding = Encoding::new(code, u16_at(format, 14)?)?;
    if channels == 0 || rate == 0 {
        return Err(Error::BadHeader);
    }

    let frames: Vec<i16> = data
        .chunks_exact(encoding.size() * channels)
        .map(|frame| {
            let sum: i64 = frame
                .chunks_exact(encoding.size())
                .map(|value| encoding.decode(value))
                .sum();
            // The average of 16-bit values always fits in 16 bits.
            (sum / channels as i64) as i16
        })
        .collect();
    if frames.is_empty() {
        return Err(Error::Empty);
    }
    Ok(Audio { rate, frames })
}

/// Makes the bytes of a WAV file with 16 bits for each frame.
///
/// The result is `None` if the audio is too long for the format.
pub fn write(audio: &Audio) -> Option<Vec<u8>> {
    const FORMAT_SIZE: u32 = 16;
    let size = u32::try_from(audio.frames.len()).ok()?.checked_mul(2)?;
    let mut out = b"RIFF".to_vec();
    out.extend(size.checked_add(36)?.to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(FORMAT_SIZE.to_le_bytes());
    out.extend(FORMAT_PCM.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(audio.rate.to_le_bytes());
    out.extend(audio.rate.wrapping_mul(2).to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(size.to_le_bytes());
    out.extend(audio.frames.iter().flat_map(|frame| frame.to_le_bytes()));
    Some(out)
}

fn find_chunk<'a>(bytes: &'a [u8], id: &[u8; 4]) -> Result<Option<&'a [u8]>, Error> {
    let mut offset = 12;
    while offset + 8 <= bytes.len() {
        let size = u32_at(bytes, offset + 4)? as usize;
        let start = offset + 8;
        let end = start.checked_add(size).ok_or(Error::Truncated)?;
        if bytes[offset..].starts_with(id) {
            return bytes.get(start..end).map(Some).ok_or(Error::Truncated);
        }
        // Chunks start at even offsets.
        offset = end + size % 2;
    }
    Ok(None)
}

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, Error> {
    match bytes.get(offset..offset + 2) {
        Some(&[a, b]) => Ok(u16::from_le_bytes([a, b])),
        _ => Err(Error::Truncated),
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    match bytes.get(offset..offset + 4) {
        Some(&[a, b, c, d]) => Ok(u32::from_le_bytes([a, b, c, d])),
        _ => Err(Error::Truncated),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(format: u16, channels: u16, bits: u16, data: &[u8]) -> Vec<u8> {
        let mut bytes = b"RIFF\0\0\0\0WAVE".to_vec();
        // The odd size makes sure that the reader skips the pad byte.
        bytes.extend(b"junk\x01\0\0\0\xFF\0");
        bytes.extend(b"fmt \x10\0\0\0");
        bytes.extend(format.to_le_bytes());
        bytes.extend(channels.to_le_bytes());
        bytes.extend(22050u32.to_le_bytes());
        bytes.extend([0; 6]);
        bytes.extend(bits.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(data);
        bytes
    }

    #[test]
    fn decodes_each_encoding() {
        let float: Vec<u8> = [1.0f32, -2.0]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        type Case<'a> = (u16, u16, u16, &'a [u8], &'a [i16]);
        let cases: [Case; 6] = [
            (1, 1, 8, &[0, 128, 255], &[-32768, 0, 32512]),
            (1, 1, 16, &[0, 0x80, 0xFF, 0x7F], &[-32768, 32767]),
            (1, 2, 16, &[100, 0, 44, 1], &[200]),
            (1, 1, 24, &[9, 0, 0x80], &[-32768]),
            (1, 1, 32, &[9, 9, 1, 0], &[1]),
            (3, 1, 32, &float, &[32767, -32767]),
        ];
        for (format, channels, bits, data, expected) in cases {
            let audio = read(&wav(format, channels, bits, data)).unwrap();
            assert_eq!(audio.rate, 22050);
            assert_eq!(audio.frames, expected, "format {format}, {bits} bits");
        }
    }

    #[test]
    fn rejects_bad_files() {
        let good = wav(1, 1, 16, &[1, 0, 2, 0]);
        let cases = [
            (b"OggS".to_vec(), Error::NotWav),
            (good[..good.len() - 1].to_vec(), Error::Truncated),
            (good[..12].to_vec(), Error::MissingChunk { id: "fmt " }),
            (
                wav(2, 1, 4, &[0]),
                Error::Unsupported { format: 2, bits: 4 },
            ),
            (wav(1, 0, 16, &[0, 0]), Error::BadHeader),
            (wav(1, 1, 16, &[]), Error::Empty),
        ];
        for (bytes, expected) in cases {
            assert_eq!(read(&bytes), Err(expected));
        }
    }
}
