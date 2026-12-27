//! The compression of samples in Impulse Tracker modules.
//!
//! A block has 32 KiB of audio. It contains the differences between the values, and the number of
//! bits for each difference changes in the block.

/// The size of the audio in a block, in bytes.
const BLOCK_SIZE: usize = 0x8000;

/// The format of the values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bits {
    Eight,
    Sixteen,
}

impl Bits {
    /// The size of a value, in bits.
    fn size(self) -> u32 {
        match self {
            Bits::Eight => 8,
            Bits::Sixteen => 16,
        }
    }

    /// The size of the number that changes the width, if the width is small.
    fn width_size(self) -> u32 {
        match self {
            Bits::Eight => 3,
            Bits::Sixteen => 4,
        }
    }

    /// Gives the value of the lowest bits of a number, in the 16-bit range.
    fn value(self, number: u32) -> i16 {
        match self {
            Bits::Eight => i16::from(number as u8 as i8) << 8,
            Bits::Sixteen => number as u16 as i16,
        }
    }
}

struct BitReader<'a> {
    bytes: &'a [u8],
    /// The index of the next bit. The lowest bit of a byte is the first.
    position: usize,
}

impl BitReader<'_> {
    fn read(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0, |value, bit| {
            let byte = self.bytes.get(self.position / 8)?;
            let set = u32::from(byte >> (self.position % 8) & 1);
            self.position += 1;
            Some(value | set << bit)
        })
    }
}

/// Reads `count` values. `is_double` selects the format of version 2.15, which contains the
/// differences of the differences.
///
/// The second result is the number of bytes. If the data is not complete, the list is shorter.
pub fn decompress(bytes: &[u8], count: usize, bits: Bits, is_double: bool) -> (Vec<i16>, usize) {
    let block_values = BLOCK_SIZE / (bits.size() as usize / 8);
    let (mut out, mut position) = (Vec::new(), 0);
    while out.len() < count {
        let Some(&[low, high]) = bytes.get(position..position + 2) else {
            break;
        };
        let start = position + 2;
        let end = start + usize::from(u16::from_le_bytes([low, high]));
        let block = &bytes[start..end.min(bytes.len())];
        let wanted = block_values.min(count - out.len());
        let values = decompress_block(block, wanted, bits, is_double);
        let is_complete = values.len() == wanted;
        out.extend(values);
        position = end.min(bytes.len());
        if !is_complete {
            break;
        }
    }
    (out, position)
}

fn decompress_block(bytes: &[u8], count: usize, bits: Bits, is_double: bool) -> Vec<i16> {
    let size = bits.size();
    let mut reader = BitReader { bytes, position: 0 };
    let mut width = size + 1;
    let (mut first, mut second) = (0u32, 0u32);
    let mut out = Vec::new();
    while out.len() < count {
        let Some(code) = reader.read(width) else {
            break;
        };
        let new_width = match width {
            1..=6 if code == 1 << (width - 1) => match reader.read(bits.width_size()) {
                Some(code) => Some(code + 1),
                None => break,
            },
            1..=6 => None,
            _ if width <= size => {
                // The codes around the smallest value change the width.
                let border = (((1 << size) - 1) >> (size + 1 - width)) - size / 2;
                (border + 1..=border + size)
                    .contains(&code)
                    .then(|| code - border)
            }
            _ if code >> size == 1 => {
                width = (code & 0xFF) + 1;
                if width > size + 1 {
                    break;
                }
                continue;
            }
            _ => None,
        };
        if let Some(new) = new_width {
            // The new width is never the same as the old width, so the code skips it.
            width = if new < width { new } else { new + 1 };
            continue;
        }
        let shift = 32 - width.min(size);
        let difference = ((code << shift) as i32 >> shift) as u32;
        first = first.wrapping_add(difference);
        second = second.wrapping_add(first);
        out.push(bits.value(if is_double { second } else { first }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EIGHT: [i16; 10] = [0, 256, -256, 768, 10240, -23040, -32768, 32512, 0, 0];
    const SIXTEEN: [i16; 10] = [0, 5, -3, 200, -9000, 32767, -32768, -1, 0, 7];

    /// Blocks that change the width many times.
    const BLOCKS: [(Bits, bool, [i16; 10], &[u8]); 4] = [
        (
            Bits::Eight,
            false,
            EIGHT,
            b"\x0F\0\x00\x02\x66\xCC\x11\xD8\xD2\xD0\x8F\xB6\x80\xFB\x40\x00\x00",
        ),
        (
            Bits::Eight,
            true,
            EIGHT,
            b"\x0F\0\x00\x02\x66\xCA\x19\xD8\xD0\x30\x0B\x17\x83\xA5\xA1\xA0\x3F",
        ),
        (
            Bits::Sixteen,
            false,
            SIXTEEN,
            b"\x19\0\x00\x00\x06\x00\x16\x0E\x86\xB8\x4C\x81\x10\xDC\x03\xE0\xC9\xA8\x00\x00\xFF\x7F\x02\x00\x10\x00\x3C",
        ),
        (
            Bits::Sixteen,
            true,
            SIXTEEN,
            b"\x19\0\x00\x00\x06\x00\x16\xCE\x84\x38\x4D\x81\x45\xDB\x8B\xE3\x01\x50\x9B\x8B\xFF\x1F\x01\x40\x06\x00\x00",
        ),
    ];

    #[test]
    fn decompresses_a_block() {
        for (bits, is_double, expected, bytes) in BLOCKS {
            let (values, used) = decompress(bytes, 10, bits, is_double);
            assert_eq!(values, expected, "{bits:?} {is_double}");
            assert_eq!(used, bytes.len(), "{bits:?} {is_double}");
        }
    }

    #[test]
    fn gives_the_first_part_of_a_block_that_is_not_complete() {
        for (bits, is_double, expected, bytes) in BLOCKS {
            for length in 0..bytes.len() {
                let (values, _) = decompress(&bytes[..length], 10, bits, is_double);
                assert!(expected.starts_with(&values), "{bits:?} {length}");
            }
        }
    }
}
