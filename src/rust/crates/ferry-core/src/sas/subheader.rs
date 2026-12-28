//! What a subheader on a page of a SAS7BDAT file holds.
//!
//! In compressed files the rows are subheaders too. A row that SAS stored as
//! it is, as it doesn't get shorter by compressing it, has the same compression
//! code as a metadata subheader, and only the signature that metadata starts
//! with tells them apart. The row's own bytes can look like one, so as much of
//! the signature is compared as there is of it.

use crate::sas::types::{Endian, Format};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SubheaderKind {
    RowSize,
    ColumnSize,
    ColumnText,
    ColumnName,
    ColumnAttributes,
    ColumnFormat,
    /// Metadata with nothing in it that a reader needs.
    Unused,
    /// Not metadata: a row.
    Row,
}

const ROW_SIZE: u32 = 0xF7F7_F7F7;
const COLUMN_SIZE: u32 = 0xF6F6_F6F6;
const COUNTS: u32 = 0xFFFF_FC00;
const COLUMN_FORMAT: u32 = 0xFFFF_FBFE;
const COLUMN_ATTRIBUTES: u32 = 0xFFFF_FFFC;
const COLUMN_TEXT: u32 = 0xFFFF_FFFD;
const COLUMN_NAME: u32 = 0xFFFF_FFFF;
/// `0xFFFFFFFE` (the column list) and the others starting with these bits.
const UNUSED_MASK: u32 = 0xFFFF_FFF8;

impl SubheaderKind {
    /// The kind of a subheader stored uncompressed, from its first `bytes`:
    /// at least 8 in a 64-bit file and 4 in a 32-bit one, else `None`.
    pub(crate) fn of(bytes: &[u8], format: Format, endian: Endian) -> Option<Self> {
        let word = |at: usize| {
            let bytes = bytes.get(at..at + 4)?.try_into().ok()?;
            Some(match endian {
                Endian::Little => u32::from_le_bytes(bytes),
                Endian::Big => u32::from_be_bytes(bytes),
            })
        };
        let first = word(0)?;
        if format == Format::Bit32 {
            return Some(Self::of_signature(first));
        }
        let second = word(4)?;
        Some(match endian {
            // The 32-bit signature extended to 64 bits, by its sign bit but
            // for the row and column sizes.
            Endian::Little => match (first, second) {
                (ROW_SIZE | COLUMN_SIZE, 0) | (_, u32::MAX) => Self::of_signature(first),
                _ => Self::Row,
            },
            // The row and column sizes have their signature first and anything
            // after it.
            Endian::Big => match first {
                ROW_SIZE | COLUMN_SIZE => Self::of_signature(first),
                u32::MAX => Self::of_signature(second),
                _ => Self::Row,
            },
        })
    }

    fn of_signature(signature: u32) -> Self {
        match signature {
            ROW_SIZE => Self::RowSize,
            COLUMN_SIZE => Self::ColumnSize,
            COLUMN_TEXT => Self::ColumnText,
            COLUMN_NAME => Self::ColumnName,
            COLUMN_ATTRIBUTES => Self::ColumnAttributes,
            COLUMN_FORMAT => Self::ColumnFormat,
            COUNTS => Self::Unused,
            _ if signature & UNUSED_MASK == UNUSED_MASK => Self::Unused,
            _ => Self::Row,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(bytes: [u8; 8], format: Format, endian: Endian) -> SubheaderKind {
        SubheaderKind::of(&bytes, format, endian).unwrap()
    }

    #[test]
    fn signatures_name_metadata() {
        use Endian::{Big, Little};
        use Format::{Bit32, Bit64};

        // As SAS writes them, in files of each layout.
        let row_size = [0xF7, 0xF7, 0xF7, 0xF7, 0, 0, 0, 0];
        for (format, endian) in [(Bit32, Little), (Bit32, Big), (Bit64, Little), (Bit64, Big)] {
            assert_eq!(kind(row_size, format, endian), SubheaderKind::RowSize);
        }
        let text = 0xFFFF_FFFF_FFFF_FFFD_u64;
        assert_eq!(
            kind(text.to_le_bytes(), Bit64, Little),
            SubheaderKind::ColumnText
        );
        assert_eq!(
            kind(text.to_be_bytes(), Bit64, Big),
            SubheaderKind::ColumnText
        );
        let text = [0xFF, 0xFF, 0xFF, 0xFD, 1, 2, 3, 4];
        assert_eq!(kind(text, Bit32, Big), SubheaderKind::ColumnText);
        let counts = 0xFFFF_FFFF_FFFF_FC00_u64;
        assert_eq!(
            kind(counts.to_le_bytes(), Bit64, Little),
            SubheaderKind::Unused
        );
    }

    #[test]
    fn numbers_that_start_like_a_signature_are_rows() {
        // The numbers of ReadStat's test of this.
        for number in [
            0.0010449746331455659,
            -1.3177858745490654e-51,
            4.4841929648653507e-13,
        ] {
            let bytes = f64::to_le_bytes(number);
            assert_eq!(
                kind(bytes, Format::Bit64, Endian::Little),
                SubheaderKind::Row
            );
        }
    }

    #[test]
    fn missing_values_are_rows() {
        // `.` and `.A`
        for bits in [0xFFFF_FE00_0000_0000_u64, 0xFFFF_FD00_0000_0000] {
            for format in [Format::Bit32, Format::Bit64] {
                let le = kind(bits.to_le_bytes(), format, Endian::Little);
                let be = kind(bits.to_be_bytes(), format, Endian::Big);
                assert_eq!((le, be), (SubheaderKind::Row, SubheaderKind::Row));
            }
        }
    }

    #[test]
    fn too_few_bytes_have_no_kind() {
        assert_eq!(
            SubheaderKind::of(&[0xF7; 4], Format::Bit64, Endian::Little),
            None
        );
        assert_eq!(
            SubheaderKind::of(&[0xF7; 3], Format::Bit32, Endian::Little),
            None
        );
    }
}
