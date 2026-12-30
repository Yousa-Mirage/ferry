//! Reading the parts that all sections of a Stata file are made of: tags, and
//! integers in the file's byte order.

use crate::stata::error::{Error, Result};
use crate::stata::types::Endian;
use byteorder::{BigEndian, LittleEndian, ReadBytesExt};
use std::io::Read;

/// Read `tag`, or fail if there is anything else.
pub fn read_tag<R: Read>(reader: &mut R, tag: &[u8]) -> Result<()> {
    let mut buf = vec![0u8; tag.len()];
    reader.read_exact(&mut buf)?;
    if buf != tag {
        return Err(Error::Parse(format!(
            "expected tag {:?}, got {:?}",
            String::from_utf8_lossy(tag),
            String::from_utf8_lossy(&buf)
        )));
    }
    Ok(())
}

pub fn read_u16_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<u16> {
    Ok(match endian {
        Endian::Little => reader.read_u16::<LittleEndian>()?,
        Endian::Big => reader.read_u16::<BigEndian>()?,
    })
}

pub fn read_u32_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<u32> {
    Ok(match endian {
        Endian::Little => reader.read_u32::<LittleEndian>()?,
        Endian::Big => reader.read_u32::<BigEndian>()?,
    })
}

pub fn read_u64_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<u64> {
    Ok(match endian {
        Endian::Little => reader.read_u64::<LittleEndian>()?,
        Endian::Big => reader.read_u64::<BigEndian>()?,
    })
}

pub fn read_i32_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<i32> {
    Ok(match endian {
        Endian::Little => reader.read_i32::<LittleEndian>()?,
        Endian::Big => reader.read_i32::<BigEndian>()?,
    })
}
