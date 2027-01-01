//! Small text-decoding helpers shared across the sas/stata/spss readers.

use crate::encoding::TextEncoding;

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

/// The text of a file's metadata, e.g. a label: [`TextEncoding::decode_into`]
/// of `bytes` before their first NUL, which ends a text as in C.
pub(crate) fn decode_field(bytes: &[u8], encoding: TextEncoding) -> String {
    let mut out = String::new();
    encoding.decode_into(up_to_nul(bytes), &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::{TextEncoding, first_8_bytes, trim_trailing_pad, up_to_nul};
    use encoding_rs::{
        BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, SHIFT_JIS, UTF_8, WINDOWS_1252,
    };

    fn decode_field(bytes: &[u8], encoding: &'static Encoding) -> String {
        super::decode_field(bytes, TextEncoding::web(encoding))
    }

    #[test]
    fn a_nul_ends_a_text() {
        assert_eq!(up_to_nul(b"ab\0cd\0"), b"ab");
        assert_eq!(up_to_nul(b"ab"), b"ab");
        assert_eq!(decode_field(b"ab\0cd", UTF_8), "ab");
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

    /// `text` encoded in `encoding`.
    fn encoded(text: &str, encoding: &'static Encoding) -> Vec<u8> {
        let (bytes, _, unmappable) = encoding.encode(text);
        assert!(!unmappable, "{text:?} in {}", encoding.name());
        bytes.into_owned()
    }

    const MULTI_BYTE: [&Encoding; 7] = [UTF_8, GBK, GB18030, BIG5, SHIFT_JIS, EUC_JP, EUC_KR];

    /// A multi-byte character in each encoding: CJK text all of them have.
    const CHAR: &str = "\u{4e2d}"; // 中

    #[test]
    fn whole_text_is_decoded() {
        for encoding in MULTI_BYTE {
            let text = format!("ab{CHAR}cd{CHAR}");
            assert_eq!(
                decode_field(&encoded(&text, encoding), encoding),
                text,
                "{}",
                encoding.name()
            );
        }
        assert_eq!(
            decode_field(b"D\xfcsseldorf", WINDOWS_1252),
            "D\u{fc}sseldorf"
        );
        assert_eq!(decode_field(b"", UTF_8), "");
    }

    #[test]
    fn a_character_cut_off_at_the_end_is_dropped() {
        for encoding in MULTI_BYTE {
            let bytes = encoded(&format!("ab{CHAR}"), encoding);
            for cut in 1..encoded(CHAR, encoding).len() {
                let field = &bytes[..bytes.len() - cut];
                assert_eq!(
                    decode_field(field, encoding),
                    "ab",
                    "{} cut {cut}",
                    encoding.name()
                );
            }
        }
        // The last byte of a 4-byte UTF-8 character cut off.
        assert_eq!(decode_field(b"ab\xf0\x9f\x98", UTF_8), "ab");
        // A GB18030 4-byte character cut off after 2 bytes.
        let four = encoded("\u{20000}", GB18030);
        assert_eq!(four.len(), 4);
        assert_eq!(decode_field(&[b"ab", &four[..2]].concat(), GB18030), "ab");
    }

    #[test]
    fn malformed_bytes_before_the_end_become_replacement_characters() {
        assert_eq!(decode_field(b"ab\xffdef", UTF_8), "ab\u{fffd}def");
        assert_eq!(decode_field(b"\xe4\xb8xyz", UTF_8), "\u{fffd}xyz");
        // A lead byte followed by a byte that can't continue it.
        let lead = encoded(CHAR, GBK)[0];
        assert_eq!(decode_field(&[b'a', lead, 0x20, b'b'], GBK), "a\u{fffd} b");
    }

    #[test]
    fn a_malformed_byte_at_the_end_that_starts_no_character_becomes_a_replacement_character() {
        assert_eq!(decode_field(b"ab\xff", UTF_8), "ab\u{fffd}");
        assert_eq!(decode_field(b"ab\x80", UTF_8), "ab\u{fffd}");
    }

    #[test]
    fn a_bom_is_kept_as_text() {
        assert_eq!(decode_field(b"\xef\xbb\xbfab", UTF_8), "\u{feff}ab");
    }

    /// Whether `bytes` had malformed sequences, and whether they end inside a
    /// character, decoded as `encoding`.
    fn flaws(bytes: &[u8], encoding: &'static Encoding) -> (bool, bool) {
        let flaws = TextEncoding::web(encoding).decode_into(bytes, &mut String::new());
        (flaws.invalid, flaws.cut_off)
    }

    #[test]
    fn malformed_bytes_are_reported() {
        assert_eq!(flaws(b"ab\xffdef", UTF_8), (true, false));
        assert_eq!(flaws(b"ab\xff", UTF_8), (true, false));
        assert_eq!(flaws(&[b'a', 0x81, 0x20, b'b'], GBK), (true, false));
        assert_eq!(flaws(b"\xff\xe4\xb8", UTF_8), (true, true));
    }

    #[test]
    fn a_cut_off_last_character_is_reported() {
        for encoding in MULTI_BYTE {
            let text = encoded(&format!("ab{CHAR}"), encoding);
            let name = encoding.name();
            assert_eq!(flaws(&text, encoding), (false, false), "{name}");
            let cut_off = &text[..text.len() - 1];
            assert_eq!(flaws(cut_off, encoding), (false, true), "{name}");
        }
        assert_eq!(flaws(b"D\xfcsseldorf", WINDOWS_1252), (false, false));
    }
}
