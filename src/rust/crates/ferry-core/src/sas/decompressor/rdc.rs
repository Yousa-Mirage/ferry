//! RDC (SASYZCR2) decompression.
//!
//! The data is in groups of 16 items: a big-endian word with a bit for each,
//! the first item's highest, then the items. If its bit is 0, an item is a byte
//! of the row, else a command, whose first byte has its kind in the high 4 bits.

use crate::sas::error::{Error, Result};

// The kinds of commands. Those from 3 to 15 copy as many bytes.
const SHORT_RUN: u8 = 0;
const LONG_RUN: u8 = 1;
const LONG_COPY: u8 = 2;

pub struct RdcDecompressor {}

impl RdcDecompressor {
    pub fn new() -> Self {
        Self {}
    }

    /// Decompress into a pre-allocated buffer, without allocating.
    pub fn decompress_into(&mut self, input: &[u8], output: &mut [u8]) -> Result<usize> {
        let len = Self::decompress(input, output)?;
        if let Some(rest) = output.get_mut(len..) {
            rest.fill(0);
        }
        Ok(len)
    }

    /// Decode `input` until `output` is full, or a command or byte is cut off.
    /// Returns the length of what was decoded, with the whole of the last
    /// command, which can be past the end of `output`.
    fn decompress(mut input: &[u8], output: &mut [u8]) -> Result<usize> {
        let mut len = 0;
        // The bits of the items left in the group, from the highest.
        let mut control = 0_u16;
        let mut items = 0;
        while len < output.len() {
            if items == 0 {
                let Some((&word, rest)) = input.split_first_chunk() else {
                    break;
                };
                (control, items, input) = (u16::from_be_bytes(word), 16, rest);
            }

            let literals = control.leading_zeros().min(items);
            if literals > 0 {
                let n = (literals as usize).min(input.len()).min(output.len() - len);
                let (bytes, rest) = input.split_at(n);
                output[len..len + n].copy_from_slice(bytes);
                len += n;
                if n < literals as usize {
                    break;
                }
                control = control.unbounded_shl(literals);
                items -= literals;
                input = rest;
                continue;
            }

            let Some((&command, operands)) = input.split_first() else {
                break;
            };
            let (kind, low) = (command >> 4, usize::from(command & 0x0F));
            let rest = match (kind, operands) {
                (SHORT_RUN, &[byte, ref rest @ ..]) => {
                    len = write_run(output, len, byte, low + 3);
                    rest
                }
                (LONG_RUN, &[high, byte, ref rest @ ..]) => {
                    len = write_run(output, len, byte, low + (usize::from(high) << 4) + 19);
                    rest
                }
                (LONG_COPY, &[high, count, ref rest @ ..]) => {
                    let distance = low + (usize::from(high) << 4) + 3;
                    len = copy_back(output, len, distance, usize::from(count) + 16)?;
                    rest
                }
                (3.., &[high, ref rest @ ..]) => {
                    let distance = low + (usize::from(high) << 4) + 3;
                    len = copy_back(output, len, distance, usize::from(kind))?;
                    rest
                }
                // Its operands are cut off.
                _ => break,
            };
            control <<= 1;
            items -= 1;
            input = rest;
        }
        Ok(len)
    }
}

/// Write `count` times `byte` at `len`, as far as `output` goes. Returns the
/// new length, with those that don't fit.
fn write_run(output: &mut [u8], len: usize, byte: u8, count: usize) -> usize {
    let end = (len + count).min(output.len());
    output[len..end].fill(byte);
    len + count
}

/// Copy the `count` bytes that start `distance` before `len` to `len`, as far
/// as `output` goes. They can include bytes that this copies: with a `distance`
/// of 3, the last 3 bytes are repeated. Returns the new length, with those that
/// don't fit.
fn copy_back(output: &mut [u8], len: usize, distance: usize, count: usize) -> Result<usize> {
    let Some(from) = len.checked_sub(distance) else {
        return Err(Error::Decompression(format!(
            "RDC: Invalid offset {distance} with current position {len}"
        )));
    };
    let end = (len + count).min(output.len());
    // For a few bytes, a call to copy them takes longer than the loop.
    if count >= 16 && distance >= count {
        output.copy_within(from..from + (end - len), len);
    } else {
        let bytes = &mut output[from..end];
        for i in distance..bytes.len() {
            bytes[i] = bytes[i - distance];
        }
    }
    Ok(len + count)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `input` decodes to, in a row of `row_len` bytes, and its length.
    fn decoded(input: &[u8], row_len: usize) -> (Vec<u8>, usize) {
        // The row before is still there.
        let mut row = vec![0xEE; row_len];
        let len = RdcDecompressor::new()
            .decompress_into(input, &mut row)
            .unwrap();
        row.truncate(len);
        (row, len)
    }

    /// The length `input` decodes to, for a row of 20 bytes.
    fn decoded_length(input: &[u8]) -> usize {
        decoded(input, 20).1
    }

    /// `literals`, then `command`, in groups of 16.
    fn encoded(literals: &[u8], command: &[u8]) -> Vec<u8> {
        let mut items: Vec<&[u8]> = literals.chunks(1).collect();
        items.push(command);
        let groups = items.chunks(16).enumerate().flat_map(|(i, group)| {
            let position = literals.len().checked_sub(16 * i);
            let word = match position {
                Some(position @ 0..16) => 0x8000_u16 >> position,
                _ => 0,
            };
            [&word.to_be_bytes(), group.concat().as_slice()].concat()
        });
        groups.collect()
    }

    #[test]
    fn a_command_cut_off_decodes_to_what_is_there() {
        // Two literals, and nothing more; a literal, and commands without their
        // operands: insert 3 or 19 or more bytes, copy 16 or more, or 3.
        assert_eq!(decoded_length(&[0, 0, b'a', b'b']), 2);
        for command in [0x00, 0x10, 0x20, 0x30] {
            assert_eq!(decoded_length(&[0x40, 0, b'a', command]), 1, "{command:#x}");
        }
        // Without the second of them.
        for command in [0x10, 0x20] {
            assert_eq!(decoded_length(&[0x40, 0, b'a', command, 0]), 1);
        }
        // Half a control word.
        assert_eq!(decoded_length(&[0]), 0);
    }

    #[test]
    fn a_command_past_the_end_of_the_row_counts_in_full() {
        // 18 bytes, then 3 more, or a copy of the last 3 of them.
        assert_eq!(decoded_length(&[0xC0, 0, 0x0F, b'x', 0x00, b'y']), 21);
        assert_eq!(decoded_length(&[0xC0, 0, 0x0F, b'x', 0x30, 0]), 21);
    }

    #[test]
    fn literals_are_copied_until_the_row_is_full() {
        let text: Vec<u8> = (0..100).collect();
        // At its end is a run of 3 bytes.
        let input = encoded(&text, &[0x00, 7]);
        for row_len in 0..=100 {
            assert_eq!(decoded(&input, row_len).0, text[..row_len]);
        }
        assert_eq!(decoded(&input, 103).0, [&text[..], &[7; 3]].concat());
    }

    #[test]
    fn runs_repeat_a_byte() {
        for (command, count) in [
            (&[0x00, b'x'][..], 3),
            (&[0x0F, b'x'], 18),
            (&[0x10, 0, b'x'], 19),
            (&[0x1F, 0xFF, b'x'], 15 + 255 * 16 + 19),
        ] {
            let expected = [&b"ab"[..], &vec![b'x'; count]].concat();
            let row = decoded(&encoded(b"ab", command), count + 2);
            assert_eq!(row, (expected, count + 2));
        }
    }

    #[test]
    fn copies_repeat_what_they_overlap() {
        let text: Vec<u8> = (0..60).collect();
        for distance in 3..=60_usize {
            let (low, high) = ((distance - 3) as u8 & 0x0F, ((distance - 3) >> 4) as u8);
            let short = (3..=15).map(|count| (usize::from(count), vec![count << 4 | low, high]));
            let long = (0..=100).map(|n| (usize::from(n) + 16, vec![0x20 | low, high, n]));
            for (count, command) in short.chain(long) {
                let copied = text[60 - distance..].iter().cycle().take(count);
                let expected: Vec<u8> = text.iter().chain(copied).copied().collect();
                let input = encoded(&text, &command);
                assert_eq!(decoded(&input, 60 + count).0, expected);
                // The row ends within the copy.
                assert_eq!(
                    decoded(&input, 61 + count / 2).0,
                    expected[..61 + count / 2]
                );
            }
        }
    }

    #[test]
    fn a_copy_from_before_the_row_is_an_error() {
        // 3 bytes back, of 2.
        let input = encoded(b"ab", &[0x30, 0]);
        let result = RdcDecompressor::new().decompress_into(&input, &mut [0; 20]);
        assert!(matches!(result, Err(Error::Decompression(_))));
    }
}
