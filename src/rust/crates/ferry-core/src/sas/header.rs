use crate::buffer::Buffer;
use crate::constants::*;
use crate::error::{Error, Result};
use crate::types::{Endian, Format, Header};
use chrono::{DateTime, Utc};
use std::io::{Read, Seek, SeekFrom};

/// Check the file header, validate magic number, and detect endian/format
pub fn check_header<R: Read + Seek>(reader: &mut R) -> Result<(Endian, Format)> {
    // Read initial header bytes
    let mut header_bytes = vec![0u8; HEADER_SIZE];
    reader.read_exact(&mut header_bytes)?;

    // Check magic number
    if &header_bytes[0..32] != MAGIC_NUMBER {
        return Err(Error::InvalidMagicNumber);
    }

    // Detect format: byte 32 == '3' means 64-bit
    let format = if header_bytes[32] == b'3' {
        Format::Bit64
    } else {
        Format::Bit32
    };

    // Detect endianness: byte 37 == 0x01 means little-endian
    let endian = if header_bytes[37] == 0x01 {
        Endian::Little
    } else {
        Endian::Big
    };

    Ok((endian, format))
}

/// Read what reading the data needs of the header
pub fn read_header<R: Read + Seek>(
    reader: &mut R,
    endian: Endian,
    format: Format,
) -> Result<Header> {
    // Seek back to start and read header again
    reader.seek(SeekFrom::Start(0))?;
    let mut header_bytes = vec![0u8; HEADER_SIZE];
    reader.read_exact(&mut header_bytes)?;

    let buf = Buffer::from_vec(header_bytes, endian);

    // Calculate alignment offsets
    let align1 = if buf.get_u8(35)? == b'3' { 4 } else { 0 };
    let align2 = if buf.get_u8(32)? == b'3' { 4 } else { 0 };

    Ok(Header {
        format,
        endian,
        date_created: sas_date_to_datetime(buf.get_f64(164 + align1)?),
        date_modified: sas_date_to_datetime(buf.get_f64(172 + align1)?),
        header_length: buf.get_u32(196 + align1)? as usize,
        page_length: buf.get_u32(200 + align1)? as usize,
        sas_release: buf.get_string(216 + align1 + align2, 8)?,
        encoding_byte: buf.get_u8(70)?,
    })
}

/// Convert SAS datetime (seconds since 1960-01-01 00:00:00) to UTC DateTime
fn sas_date_to_datetime(sas_seconds: f64) -> DateTime<Utc> {
    if sas_seconds.is_nan() || sas_seconds == 0.0 {
        return DateTime::default();
    }

    // Convert from SAS epoch (1960-01-01) to Unix epoch (1970-01-01)
    let offset = SAS_EPOCH_OFFSET_DAYS as i64 * SECONDS_PER_DAY;
    let unix_seconds = (sas_seconds as i64).saturating_sub(offset);
    DateTime::from_timestamp(unix_seconds, 0).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    #[test]
    fn test_sas_date_conversion() {
        // Test that SAS epoch (0) converts correctly
        let dt = sas_date_to_datetime(0.0);
        assert_eq!(dt.year(), 1970); // Should be Unix epoch since 0 is treated as missing

        // Test a known date: 2020-01-01 00:00:00 is 1893456000 seconds from 1960-01-01
        let dt = sas_date_to_datetime(1893456000.0);
        assert_eq!(dt.year(), 2020);
        assert_eq!(dt.month(), 1);
        assert_eq!(dt.day(), 1);
    }
}
