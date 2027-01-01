//! Small text-decoding helpers shared across the sas/stata/spss readers.

use crate::encoding::TextEncoding;
use std::borrow::Cow;

/// Trim trailing space and NUL padding from a fixed-width string field.
///
/// Wide fields are mostly padding, so this looks at many bytes at a time. Those
/// of padding, 0x20 and 0, are the ones with no bits but that of a space.
#[inline]
pub(crate) fn trim_trailing_pad(mut bytes: &[u8]) -> &[u8] {
    const SPACES: u64 = u64::from_ne_bytes([b' '; 8]);
    while let Some((before, last)) = bytes.split_last_chunk::<32>()
        && last.iter().fold(0, |bits, byte| bits | byte) & !b' ' == 0
    {
        bytes = before;
    }
    loop {
        let (before, last) = match bytes.split_last_chunk::<8>() {
            Some((before, last)) => (before, *last),
            None => (&[][..], first_8_bytes(bytes)),
        };
        let text = u64::from_le_bytes(last) & !SPACES;
        if text != 0 {
            let padding = text.leading_zeros() as usize / 8;
            return &bytes[..before.len() + 8 - padding];
        }
        if before.is_empty() {
            return &[];
        }
        bytes = before;
    }
}

/// The first 8 bytes of `bytes`, with zeros for those it doesn't have. For
/// short fields this is faster than copying as many bytes as they have.
#[inline]
pub(crate) fn first_8_bytes(bytes: &[u8]) -> [u8; 8] {
    if let Some(&first) = bytes.first_chunk::<8>() {
        return first;
    }
    let word = if let (Some(&first), Some(&last)) = (bytes.first_chunk(), bytes.last_chunk()) {
        // Of 4 to 7 bytes, those in both are the same in both.
        let last = u64::from(u32::from_le_bytes(last));
        u64::from(u32::from_le_bytes(first)) | last << (8 * (bytes.len() - 4))
    } else {
        let bytes = bytes.iter().enumerate();
        bytes.fold(0, |word, (i, &byte)| word | u64::from(byte) << (8 * i))
    };
    word.to_le_bytes()
}

/// SAS's C-string convention for fixed-width character columns: trim trailing
/// pad, then also stop at the first embedded NUL (a mid-string NUL
/// terminates the value, matching ReadStat's behavior).
pub(crate) fn trim_padded_c_string(bytes: &[u8]) -> &[u8] {
    up_to_nul(trim_trailing_pad(bytes))
}

/// `bytes` before their first NUL, all of them if they have none.
#[inline]
pub(crate) fn up_to_nul(bytes: &[u8]) -> &[u8] {
    // Few have one, and this is faster than looking for its position.
    if !bytes.contains(&0) {
        return bytes;
    }
    let end = bytes.iter().position(|&b| b == 0);
    &bytes[..end.unwrap_or(bytes.len())]
}

/// `bytes`, if they are UTF-8. Uses SIMD, which for long text is much faster
/// than [`std::str::from_utf8`].
#[inline]
pub(crate) fn valid_utf8(bytes: &[u8]) -> Option<&str> {
    match encoding_rs::UTF_8.decode_without_bom_handling_and_without_replacement(bytes) {
        Some(Cow::Borrowed(text)) => Some(text),
        _ => None,
    }
}

/// The text of a file's metadata, e.g. a label: [`TextEncoding::decode_into`]
/// of `bytes` before their first NUL, which ends a text as in C.
pub(crate) fn decode_field(bytes: &[u8], encoding: TextEncoding) -> String {
    let mut out = String::new();
    encoding.decode_into(up_to_nul(bytes), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::{TextEncoding, decode_field, first_8_bytes, trim_trailing_pad, up_to_nul};

    #[test]
    fn a_nul_ends_a_text() {
        assert_eq!(up_to_nul(b"ab\0cd\0"), b"ab");
        assert_eq!(up_to_nul(b"ab"), b"ab");
        assert_eq!(decode_field(b"ab\0cd", TextEncoding::UTF_8), "ab");
    }

    #[test]
    fn missing_bytes_are_zeros() {
        let bytes = [1, 2, 3, 4, 5, 6, 7, 8, 9];
        for len in 0..=bytes.len() {
            let mut expected = [0; 8];
            for (to, from) in expected.iter_mut().zip(&bytes[..len]) {
                *to = *from;
            }
            assert_eq!(first_8_bytes(&bytes[..len]), expected);
        }
    }

    #[test]
    fn utf8_is_what_the_standard_library_takes_for_it() {
        // Long enough for every width of SIMD, with a byte changed at each place.
        let text = "ab\u{e9}\u{4e2d}\u{1f600}".repeat(12);
        let same = |bytes: &[u8]| {
            let expected = std::str::from_utf8(bytes).ok();
            assert_eq!(super::valid_utf8(bytes), expected, "{bytes:x?}");
        };
        for at in 0..text.len() {
            same(&text.as_bytes()[..at]);
            for byte in [0, b'a', 0x80, 0xc0, 0xe0, 0xed, 0xf4, 0xff] {
                let mut bytes = text.clone().into_bytes();
                bytes[at] = byte;
                same(&bytes);
            }
        }
        same(text.as_bytes());
    }

    #[test]
    fn trailing_spaces_and_nuls_are_trimmed_from_text_of_any_length() {
        for text_len in 0..80 {
            for padding in 0..80 {
                // The last byte differs from a space in one bit.
                for last in [b'a', b'!', 0x60, 0x10, 0x80, 0xFF] {
                    let mut text = vec![b' '; text_len];
                    if let Some(byte) = text.last_mut() {
                        *byte = last;
                    }
                    let mut field = text.clone();
                    field.extend((0..padding).map(|i| if i % 3 == 1 { 0 } else { b' ' }));
                    assert_eq!(trim_trailing_pad(&field), text);
                }
            }
        }
    }
}
