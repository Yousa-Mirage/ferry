use crate::sas::types::Endian;

fn decode_numeric_bits(endian: Endian, bytes: &[u8]) -> u64 {
    let width = bytes.len().min(8);
    let mut bits = 0u64;
    match endian {
        Endian::Little => {
            for &b in bytes[..width].iter().rev() {
                bits = (bits << 8) | u64::from(b);
            }
        }
        Endian::Big => {
            for &b in &bytes[..width] {
                bits = (bits << 8) | u64::from(b);
            }
        }
    }
    bits << ((8 - width) * 8)
}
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

/// The bits of a numeric cell, unless it is empty.
fn number_bits(endian: Endian, bytes: &[u8]) -> Option<u64> {
    (!bytes.is_empty()).then(|| decode_numeric_bits(endian, bytes))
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
    fn infinities_are_numbers() {
        for number in [f64::INFINITY, f64::NEG_INFINITY] {
            let bytes = number.to_le_bytes();
            assert_eq!(decode_number(Endian::Little, &bytes), Some(number));
            assert_eq!(decode_missing_tag(Endian::Little, &bytes), None);
        }
    }

    #[test]
    fn short_numbers_are_their_most_significant_bytes() {
        for number in [1.0f64, 2.0] {
            let little = &number.to_le_bytes()[5..];
            assert_eq!(decode_number(Endian::Little, little), Some(number));
            let big = &number.to_be_bytes()[..3];
            assert_eq!(decode_number(Endian::Big, big), Some(number));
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
