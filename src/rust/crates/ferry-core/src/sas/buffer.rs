use crate::sas::error::{Error, Result};
use crate::sas::types::{Endian, Format};
use byteorder::{BigEndian, LittleEndian, ReadBytesExt};
use std::borrow::Cow;
use std::io::Cursor;

/// Buffer for reading bytes with endian-awareness.
///
/// Holds either an owned `Vec<u8>` or a borrowed `&[u8]`. Use `from_vec` when
/// the caller has (or wants) sole ownership of the bytes; use `from_slice`
/// when reading from a buffer someone else already owns (e.g. a page buffer
/// the caller is only scanning transiently) to avoid a redundant copy.
pub struct Buffer<'a> {
    data: Cow<'a, [u8]>,
    endian: Endian,
}

impl Buffer<'static> {
    pub fn from_vec(data: Vec<u8>, endian: Endian) -> Self {
        Self {
            data: Cow::Owned(data),
            endian,
        }
    }
}

impl<'a> Buffer<'a> {
    pub fn from_slice(data: &'a [u8], endian: Endian) -> Self {
        Self {
            data: Cow::Borrowed(data),
            endian,
        }
    }

    pub fn endian(&self) -> Endian {
        self.endian
    }

    pub fn get_bytes(&self, offset: usize, length: usize) -> Result<&[u8]> {
        slice(&self.data, offset, length)
    }

    pub fn get_u8(&self, offset: usize) -> Result<u8> {
        self.data
            .get(offset)
            .copied()
            .ok_or(Error::BufferOutOfBounds { offset, length: 1 })
    }

    pub fn get_u16(&self, offset: usize) -> Result<u16> {
        let slice = self.get_bytes(offset, 2)?;
        let mut cursor = Cursor::new(slice);
        match self.endian {
            Endian::Big => cursor.read_u16::<BigEndian>(),
            Endian::Little => cursor.read_u16::<LittleEndian>(),
        }
        .map_err(|e| e.into())
    }

    pub fn get_u32(&self, offset: usize) -> Result<u32> {
        let slice = self.get_bytes(offset, 4)?;
        let mut cursor = Cursor::new(slice);
        match self.endian {
            Endian::Big => cursor.read_u32::<BigEndian>(),
            Endian::Little => cursor.read_u32::<LittleEndian>(),
        }
        .map_err(|e| e.into())
    }

    pub fn get_u64(&self, offset: usize) -> Result<u64> {
        let slice = self.get_bytes(offset, 8)?;
        let mut cursor = Cursor::new(slice);
        match self.endian {
            Endian::Big => cursor.read_u64::<BigEndian>(),
            Endian::Little => cursor.read_u64::<LittleEndian>(),
        }
        .map_err(|e| e.into())
    }

    /// Get integer value based on format (32-bit or 64-bit)
    pub fn get_integer(&self, offset: usize, format: Format) -> Result<u64> {
        match format {
            Format::Bit32 => self.get_u32(offset).map(|v| v as u64),
            Format::Bit64 => self.get_u64(offset),
        }
    }

    /// Get string from buffer, trimming trailing whitespace and nulls
    pub fn get_string(&self, offset: usize, length: usize) -> Result<String> {
        let bytes = self.get_bytes(offset, length)?;
        let trimmed = trim_sas_string(bytes);
        // Validate on the borrowed slice first so the (rare) invalid-UTF-8
        // case never pays for a copy that just gets thrown away.
        std::str::from_utf8(trimmed)
            .map(str::to_string)
            .map_err(|_| Error::Encoding("Invalid UTF-8".to_string()))
    }
}

/// The `length` bytes of `data` at `offset`, which can be any number, as files
/// record them.
pub(crate) fn slice(data: &[u8], offset: usize, length: usize) -> Result<&[u8]> {
    offset
        .checked_add(length)
        .and_then(|end| data.get(offset..end))
        .ok_or(Error::BufferOutOfBounds { offset, length })
}

/// Trim SAS string (remove leading/trailing whitespace and trailing nulls)
pub fn trim_sas_string(bytes: &[u8]) -> &[u8] {
    // Trim trailing whitespace and nulls
    let end = bytes
        .iter()
        .rposition(|&b| b != 0 && !b.is_ascii_whitespace())
        .map(|i| i + 1)
        .unwrap_or(0);

    // If end is 0, the entire string is whitespace/null
    if end == 0 {
        return &bytes[0..0];
    }

    // Trim leading whitespace (only search up to end)
    let start = bytes[..end]
        .iter()
        .position(|&b| !b.is_ascii_whitespace())
        .unwrap_or(0);

    &bytes[start..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_trim_sas_string() {
        assert_eq!(trim_sas_string(b"hello  "), b"hello");
        assert_eq!(trim_sas_string(b"  hello  "), b"hello");
        assert_eq!(trim_sas_string(b"hello\0\0"), b"hello");
        assert_eq!(trim_sas_string(b"  hello\0\0  "), b"hello");
        assert_eq!(trim_sas_string(b""), b"");
    }

    #[test]
    fn slices_past_the_end_are_errors() {
        assert_eq!(slice(b"abc", 1, 2).unwrap(), b"bc");
        assert_eq!(slice(b"abc", 3, 0).unwrap(), b"");
        for (offset, length) in [(2, 2), (4, 0), (usize::MAX, 2), (2, usize::MAX)] {
            assert!(
                slice(b"abc", offset, length).is_err(),
                "{length} at {offset}"
            );
        }
    }

    #[test]
    fn test_buffer_reading() {
        let data = vec![0x01, 0x02, 0x03, 0x04];
        let buf = Buffer::from_vec(data, Endian::Big);

        assert_eq!(buf.get_u8(0).unwrap(), 0x01);
        assert_eq!(buf.get_u16(0).unwrap(), 0x0102);
        assert_eq!(buf.get_u32(0).unwrap(), 0x01020304);
    }
}
