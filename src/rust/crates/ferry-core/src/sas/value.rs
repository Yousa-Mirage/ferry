use crate::sas::types::Endian;
use crate::text_utils::first_8_bytes;

fn sas_tag_to_offset(tag: u8) -> Option<u8> {
    if tag == 0 || tag == b'_' {
        return Some(27);
    }
    if (2..28).contains(&tag) {
        // ReadStat's alternate tag scheme encodes .A.. .Z as 2..27.
        return Some(tag - 1);
    }
    if tag.is_ascii_uppercase() {
        return Some(tag - b'A' + 1);
    }
    None
}

/// The bits of a numeric cell, unless it is empty. A short one has the most
/// significant bytes of a number; the others are zeros.
#[inline]
fn number_bits(endian: Endian, bytes: &[u8]) -> Option<u64> {
    let missing = 8 - bytes.len().min(8);
    if missing == 8 {
        return None;
    }
    let word = first_8_bytes(bytes);
    Some(match endian {
        Endian::Little => u64::from_le_bytes(word) << (8 * missing),
        Endian::Big => u64::from_be_bytes(word),
    })
}

/// SAS's missing values are NaNs.
fn is_missing(bits: u64) -> bool {
    f64::from_bits(bits).is_nan()
}

/// The number of a cell: its first bytes, as SAS cuts numbers to the column's
/// length. `None` if it is missing.
#[inline]
pub(crate) fn decode_number(endian: Endian, bytes: &[u8]) -> Option<f64> {
    number_bits(endian, bytes)
        .filter(|&bits| !is_missing(bits))
        .map(f64::from_bits)
}

/// [`decode_number`] for cells of 8 little-endian bytes, which most are: faster,
/// as there is nothing to find out for each cell.
#[inline]
pub(crate) fn decode_double(bytes: &[u8]) -> Option<f64> {
    let number = f64::from_le_bytes(*bytes.first_chunk()?);
    (!number.is_nan()).then_some(number)
}

/// Which special missing value a cell is: 1 for `.A` to 26 for `.Z`, 27 for
/// `._`. `None` for numbers and for `.`, the plain missing value.
///
/// The bitwise NOT of bits 40 to 47 is the value's tag.
pub(crate) fn decode_missing_tag(endian: Endian, bytes: &[u8]) -> Option<u8> {
    let bits = number_bits(endian, bytes).filter(|&bits| is_missing(bits))?;
    sas_tag_to_offset(!((bits >> 40) as u8))
}

/// Convert a SAS missing offset to the label string.
/// `offset` 1–26 → `.A`–`.Z`, 27 → `._`, anything else → `.`
pub(crate) fn sas_offset_to_label(offset: u8) -> String {
    match offset {
        1..=26 => format!(".{}", (b'A' + offset - 1) as char),
        27 => "._".to_string(),
        _ => ".".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_decoded_and_nans_are_missing() {
        assert_eq!(
            decode_number(Endian::Little, &42.5f64.to_le_bytes()),
            Some(42.5)
        );
        assert_eq!(
            decode_number(Endian::Big, &42.5f64.to_be_bytes()),
            Some(42.5)
        );
        assert_eq!(decode_number(Endian::Little, &f64::NAN.to_le_bytes()), None);
        assert_eq!(decode_number(Endian::Little, &[]), None);
    }

    #[test]
    fn doubles_are_decoded_as_any_other_number() {
        // -0, subnormal numbers and missing values with tags included.
        let missing = f64::from_bits(0xffff_fe00_0000_0000);
        for number in [0.0, -0.0, 1.5, -1e300, 5e-324, f64::MAX, f64::INFINITY] {
            let decoded = decode_double(&number.to_le_bytes());
            assert_eq!(decoded.map(f64::to_bits), Some(number.to_bits()));
        }
        for number in [f64::NAN, -f64::NAN, missing] {
            assert_eq!(decode_double(&number.to_le_bytes()), None);
        }
        assert_eq!(decode_double(&[0; 7]), None);
    }

    #[test]
    fn infinities_are_numbers() {
        for number in [f64::INFINITY, f64::NEG_INFINITY] {
            let bytes = number.to_le_bytes();
            assert_eq!(decode_number(Endian::Little, &bytes), Some(number));
            assert_eq!(decode_missing_tag(Endian::Little, &bytes), None);
        }
    }

    #[test]
    fn short_numbers_are_their_most_significant_bytes() {
        let number = -1234.567_f64;
        for len in 1..=8 {
            // The number with zeros for the bytes that are cut off.
            let expected = f64::from_bits(number.to_bits() >> (64 - 8 * len) << (64 - 8 * len));
            let little = &number.to_le_bytes()[8 - len..];
            assert_eq!(decode_number(Endian::Little, little), Some(expected));
            let big = &number.to_be_bytes()[..len];
            assert_eq!(decode_number(Endian::Big, big), Some(expected));
        }
    }

    fn make_tagged_missing_bits(tag: u8) -> u64 {
        // Mirrors ReadStat writer: place bitwise-not of tag in bits [47:40].
        0x7ff0_0000_0000_0000u64 | ((!(tag) as u64) << 40)
    }

    fn tag(tag: u8) -> Option<u8> {
        decode_missing_tag(Endian::Little, &make_tagged_missing_bits(tag).to_le_bytes())
    }

    #[test]
    fn missing_tags_in_ascii() {
        assert_eq!(tag(b'X'), Some(24));
        assert_eq!(tag(b'_'), Some(27));
        assert_eq!(tag(b'.'), None);
    }

    #[test]
    fn missing_tags_as_offsets() {
        // 0 is `._`, 1 is `.` and 2 to 27 are `.A` to `.Z`.
        assert_eq!(tag(0), Some(27));
        assert_eq!(tag(1), None);
        assert_eq!(tag(2), Some(1));
        assert_eq!(tag(25), Some(24));
        assert_eq!(tag(27), Some(26));
    }

    #[test]
    fn numbers_have_no_missing_tag() {
        assert_eq!(
            decode_missing_tag(Endian::Little, &1.0f64.to_le_bytes()),
            None
        );
    }

    #[test]
    fn text_ends_at_its_padding_or_first_nul() {
        use crate::text_utils::trim_padded_c_string;
        assert_eq!(trim_padded_c_string(b"hello   "), b"hello");
        assert_eq!(trim_padded_c_string(b"        "), b"");
        // As ReadStat, which reads C strings.
        assert_eq!(trim_padded_c_string(b"\0@f"), b"");
    }
}
