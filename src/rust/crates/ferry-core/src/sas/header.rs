use crate::sas::buffer::Buffer;
use crate::sas::constants::{HEADER_SIZE, MAGIC_NUMBER};
use crate::sas::error::{Error, Result};
use crate::sas::types::{Endian, Format, Header};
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
        header_length: buf.get_u32(196 + align1)? as usize,
        page_length: buf.get_u32(200 + align1)? as usize,
        sas_release: buf.get_string(216 + align1 + align2, 8)?,
        encoding_byte: buf.get_u8(70)?,
    })
}
