//! The long strings (strLs) of a Stata file, which are stored after its rows:
//! these only refer to them.

use crate::diagnostics::TextFlaws;
use crate::source::{ReadSource, read_bytes};
use crate::stata::error::{Error, Result};
use crate::stata::io::{read_i32_endian, read_tag, read_u32_endian, read_u64_endian};
use crate::stata::reader::StataReader;
use crate::stata::types::{Endian, Metadata, VarType};
use ahash::RandomState;
use std::collections::{HashMap, HashSet};
use std::ffi::CStr;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::ops::Range;

/// The variable and the row a strL was first in, by which cells refer to it.
/// (0, 0) stands for an empty string, which isn't stored.
pub type StrlRef = (u32, u64);

/// A strL's text, and what was wrong with it.
pub type Strl = (String, TextFlaws);

/// The strLs of a file, or those of them that a read needs.
pub struct Strls {
    /// Where in `strls` each is.
    positions: HashMap<StrlRef, usize, RandomState>,
    strls: Vec<Strl>,
}

impl Strls {
    /// Only the empty string.
    fn new() -> Self {
        let mut strls = Self {
            positions: HashMap::default(),
            strls: Vec::new(),
        };
        strls.insert((0, 0), (String::new(), TextFlaws::default()));
        strls
    }

    fn insert(&mut self, key: StrlRef, strl: Strl) {
        self.positions.insert(key, self.strls.len());
        self.strls.push(strl);
    }

    /// The position of the strL that `key` refers to, if the file has it.
    pub fn position(&self, key: StrlRef) -> Option<usize> {
        self.positions.get(&key).copied()
    }

    pub fn get(&self, position: usize) -> &Strl {
        &self.strls[position]
    }
}

/// Where the rows of a read are in the file.
pub struct StoredRows {
    pub start: u64,
    pub n: usize,
    pub row_len: usize,
}

/// The strLs that a read needs: those that the cells at
/// `fields` of `rows` refer to, and maybe others.
pub fn read_strls(
    reader: &StataReader,
    rows: &StoredRows,
    fields: &[Range<usize>],
) -> Result<Strls> {
    if fields.is_empty() {
        return Ok(Strls::new());
    }
    let metadata = reader.metadata();
    let version = reader.header().version;
    let endian = reader.header().endian;
    let source = reader.source();
    let source = source.as_ref();
    // Finding out which strLs a read needs takes about as long as loading as
    // many, so it only pays off for less than half of them.
    let cells = fields.len() as u64 * rows.n as u64;
    let variables = metadata.variables.iter();
    let all_columns = variables.filter(|v| v.var_type == VarType::StrL).count();
    let all_cells = (all_columns as u64).saturating_mul(metadata.row_count);
    let wanted = if cells <= all_cells / 2 {
        Some(strl_refs(source, rows, fields, endian, version)?)
    } else {
        None
    };
    load_strls(source, metadata, endian, version, wanted)
}

/// The strLs that the cells at `fields` of `rows` refer to.
fn strl_refs(
    source: &dyn ReadSource,
    rows: &StoredRows,
    fields: &[Range<usize>],
    endian: Endian,
    ds_format: u16,
) -> Result<HashSet<StrlRef>> {
    let mut refs = HashSet::new();
    if rows.n == 0 {
        return Ok(refs);
    }
    let mut reader = BufReader::with_capacity(1 << 20, source.open_reader()?);
    reader.seek(SeekFrom::Start(rows.start))?;
    let mut row = vec![0; rows.row_len];
    for _ in 0..rows.n {
        reader.read_exact(&mut row)?;
        for field in fields {
            if let Ok(cell) = <[u8; 8]>::try_from(&row[field.clone()]) {
                refs.insert(strl_ref(cell, endian, ds_format));
            }
        }
    }
    refs.remove(&(0, 0));
    Ok(refs)
}

/// The `wanted` strLs of the file, or all.
fn load_strls(
    source: &dyn ReadSource,
    metadata: &Metadata,
    endian: Endian,
    ds_format: u16,
    mut wanted: Option<HashSet<StrlRef>>,
) -> Result<Strls> {
    // Only the formats with strLs have a map with their offset.
    let strls_offset = metadata.strls_offset.ok_or(Error::MissingMetadata)?;
    let reader = &mut BufReader::with_capacity(1 << 20, source.open_reader()?);
    reader.seek(SeekFrom::Start(strls_offset))?;
    read_tag(reader, b"<strls>")?;

    let mut strls = Strls::new();
    while !wanted.as_ref().is_some_and(HashSet::is_empty) {
        let mut tag = [0u8; 3];
        reader.read_exact(&mut tag)?;
        if &tag == b"GSO" {
            let (key, data_type, len) = read_strl_header(reader, endian, ds_format)?;
            if len < 0 {
                return Err(Error::Parse("negative strl length".to_string()));
            }
            // Text, or bytes that needn't be text, of which this reads what is
            // before the first NUL, like ReadStat.
            let is_text = matches!(data_type, 0x81 | 0x82);
            if wanted.as_mut().is_none_or(|refs| refs.remove(&key)) && is_text {
                let buf = read_bytes(reader, len as usize)?;
                let mut s = String::new();
                // Unlike `up_to_nul()`, which is for short text, this looks at
                // many bytes at a time.
                let text = CStr::from_bytes_until_nul(&buf).map_or(&buf[..], CStr::to_bytes);
                let flaws = metadata.encoding.decode_into(text, &mut s);
                strls.insert(key, (s, flaws));
            } else {
                reader.seek_relative(i64::from(len))?;
            }
        } else if &tag == b"</s" {
            read_tag(reader, b"trls>")?;
            break;
        } else {
            return Err(Error::Parse("invalid strls tag".to_string()));
        }
    }

    Ok(strls)
}

fn read_strl_header<R: Read>(
    reader: &mut R,
    endian: Endian,
    ds_format: u16,
) -> Result<(StrlRef, u8, i32)> {
    let v = read_u32_endian(reader, endian)?;
    let o = if ds_format >= 118 {
        read_u64_endian(reader, endian)?
    } else {
        read_u32_endian(reader, endian)? as u64
    };
    let mut typ = [0u8; 1];
    reader.read_exact(&mut typ)?;
    let len = read_i32_endian(reader, endian)?;
    Ok(((v, o), typ[0], len))
}

/// Decodes the 8-byte `(v, o)` reference a strL cell stores.
///
/// 117: `v` and `o` are 4 bytes each. 118: `v` is 2 bytes, `o` 6. 119: `v` is
/// 3 bytes, `o` 5. In 118+ the 8 bytes are one integer in the file's byte
/// order with `v` in the first bytes, so `v` is the low part of a
/// little-endian integer and the high part of a big-endian one.
pub fn strl_ref(bytes: [u8; 8], endian: Endian, ds_format: u16) -> StrlRef {
    if ds_format < 118 {
        let (v, o) = match endian {
            Endian::Little => (
                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            ),
            Endian::Big => (
                u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            ),
        };
        return (v, o as u64);
    }
    let v_bits = if ds_format >= 119 { 24 } else { 16 };
    let o_bits = 64 - v_bits;
    let (v, o) = match endian {
        Endian::Little => {
            let z = u64::from_le_bytes(bytes);
            (z & ((1 << v_bits) - 1), z >> v_bits)
        }
        Endian::Big => {
            let z = u64::from_be_bytes(bytes);
            (z >> o_bits, z & ((1 << o_bits) - 1))
        }
    };
    (v as u32, o)
}

#[cfg(test)]
mod tests {
    use super::strl_ref;
    use crate::stata::types::Endian;

    #[test]
    fn strl_refs_split_v_and_o_by_format_in_file_byte_order() {
        let cases = [
            ([4, 0, 0, 0, 1, 0, 0, 0], Endian::Little, 117),
            ([0, 0, 0, 4, 0, 0, 0, 1], Endian::Big, 117),
            ([4, 0, 1, 0, 0, 0, 0, 0], Endian::Little, 118),
            ([0, 4, 0, 0, 0, 0, 0, 1], Endian::Big, 118),
            ([4, 0, 0, 1, 0, 0, 0, 0], Endian::Little, 119),
            ([0, 0, 4, 0, 0, 0, 0, 1], Endian::Big, 119),
        ];
        for (cell, endian, format) in cases {
            let got = strl_ref(cell, endian, format);
            assert_eq!(got, (4, 1), "{endian:?} {format}");
        }
        // 119 allows v above 16 bits.
        let got = strl_ref([0x01, 0x00, 0x01, 0, 0, 0, 0, 0x02], Endian::Big, 119);
        assert_eq!(got, (0x01_0001, 2));
    }
}
