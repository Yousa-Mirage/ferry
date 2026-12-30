use crate::stata::error::{Error, Result};
use crate::stata::io::{read_tag, read_u16_endian, read_u32_endian, read_u64_endian};
use crate::stata::types::{Endian, Header};
use byteorder::ReadBytesExt;
use std::io::{Read, Seek, SeekFrom};

const XMLISH_TAG: &[u8] = b"<stata_dta>";

pub fn read_header<R: Read + Seek>(reader: &mut R) -> Result<Header> {
    let mut probe = [0u8; XMLISH_TAG.len()];
    reader.read_exact(&mut probe)?;

    if probe == *XMLISH_TAG {
        read_xmlish_header(reader)
    } else {
        reader.seek(SeekFrom::Start(0))?;
        read_binary_header(reader)
    }
}

fn read_binary_header<R: Read>(reader: &mut R) -> Result<Header> {
    let ds_format = reader.read_u8()? as u16;
    let byteorder = reader.read_u8()?;
    let _filetype = reader.read_u8()?;
    let _unused = reader.read_u8()?;

    // Newer files begin with a tag; older ones aren't known.
    if !(102..117).contains(&ds_format) {
        return Err(Error::NotStata);
    }
    let endian = match byteorder {
        0x00 => Endian::Little, // legacy 102/103 files
        0x01 => Endian::Big,    // DTA_HILO
        0x02 => Endian::Little, // DTA_LOHI
        _ => {
            return Err(Error::NotStata);
        }
    };

    let nvars = read_u16_endian(reader, endian)? as u32;
    let nobs = if ds_format == 102 {
        read_u16_endian(reader, endian)? as u64
    } else {
        read_u32_endian(reader, endian)? as u64
    };

    Ok(Header {
        version: ds_format,
        endian,
        nvars,
        nobs,
    })
}

fn read_xmlish_header<R: Read>(reader: &mut R) -> Result<Header> {
    read_tag(reader, b"<header>")?;

    let mut release = [0u8; 3];
    read_chunk(reader, b"<release>", &mut release, b"</release>")?;
    let ds_format = std::str::from_utf8(&release)
        .ok()
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| Error::Parse("invalid release tag".to_string()))?;

    let mut byteorder = [0u8; 3];
    read_chunk(reader, b"<byteorder>", &mut byteorder, b"</byteorder>")?;
    let endian = if &byteorder == b"MSF" {
        Endian::Big
    } else if &byteorder == b"LSF" {
        Endian::Little
    } else {
        return Err(Error::Parse("invalid byteorder tag".to_string()));
    };

    let nvars = if ds_format >= 119 {
        read_u32_tagged(reader, endian, b"<K>", b"</K>")?
    } else {
        read_u16_tagged(reader, endian, b"<K>", b"</K>")? as u32
    };

    let nobs = if ds_format >= 118 {
        read_u64_tagged(reader, endian, b"<N>", b"</N>")?
    } else {
        read_u32_tagged(reader, endian, b"<N>", b"</N>")? as u64
    };

    Ok(Header {
        version: ds_format,
        endian,
        nvars,
        nobs,
    })
}

fn read_chunk<R: Read>(reader: &mut R, start: &[u8], dst: &mut [u8], end: &[u8]) -> Result<()> {
    read_tag(reader, start)?;
    reader.read_exact(dst)?;
    read_tag(reader, end)?;
    Ok(())
}

fn read_u16_tagged<R: Read>(
    reader: &mut R,
    endian: Endian,
    start: &[u8],
    end: &[u8],
) -> Result<u16> {
    read_tag(reader, start)?;
    let v = read_u16_endian(reader, endian)?;
    read_tag(reader, end)?;
    Ok(v)
}

fn read_u32_tagged<R: Read>(
    reader: &mut R,
    endian: Endian,
    start: &[u8],
    end: &[u8],
) -> Result<u32> {
    read_tag(reader, start)?;
    let v = read_u32_endian(reader, endian)?;
    read_tag(reader, end)?;
    Ok(v)
}

fn read_u64_tagged<R: Read>(
    reader: &mut R,
    endian: Endian,
    start: &[u8],
    end: &[u8],
) -> Result<u64> {
    read_tag(reader, start)?;
    let v = read_u64_endian(reader, endian)?;
    read_tag(reader, end)?;
    Ok(v)
}
