//! The records of an SPSS .sav file's dictionary, as they are stored: how long
//! they are, but not what they mean, which `metadata.rs` knows. Their text is
//! in an encoding that is only known once all of them are read.

use crate::source::{capacity, read_bytes};
use crate::spss::error::{Error, Result};
use crate::spss::types::Endian;
use std::io::Read;

const VARIABLE: u32 = 2;
const VALUE_LABELS: u32 = 3;
const VALUE_LABEL_VARIABLES: u32 = 4;
const DOCUMENT: u32 = 6;
const EXTENSION: u32 = 7;
const END: u32 = 999;

/// The dictionary's records of each kind, in the file's order.
#[derive(Debug, Default)]
pub struct Records {
    pub variables: Vec<VariableRecord>,
    pub value_labels: Vec<ValueLabelsRecord>,
    extensions: Vec<ExtensionRecord>,
}

impl Records {
    pub fn of_subtype(
        &self,
        subtype: Subtype,
    ) -> impl DoubleEndedIterator<Item = &ExtensionRecord> {
        self.extensions.iter().filter(move |r| r.subtype == subtype)
    }
}

/// A variable, with the records that continue it if it is a string.
#[derive(Debug)]
pub struct VariableRecord {
    pub name: [u8; 8],
    /// Bytes of a string, 0 for a number.
    pub string_len: usize,
    pub print_format: i32,
    pub label: Option<Vec<u8>>,
    pub missing_values: Vec<[u8; 8]>,
    /// Whether the first two of the missing values are the ends of a range.
    pub missing_range: bool,
    continuations: usize,
}

impl VariableRecord {
    /// How many segments of 8 bytes it has in a row.
    pub fn width(&self) -> usize {
        match self.continuations {
            // Some writers, like IBM SPSS Modeler, leave out the records that
            // continue strings, but not the segments in the data.
            0 => self.string_len.div_ceil(8).max(1),
            n => n + 1,
        }
    }
}

#[derive(Debug)]
pub struct ValueLabelsRecord {
    /// Values and their labels, which are padded.
    pub labels: Vec<([u8; 8], Vec<u8>)>,
    /// The segments of a row, counted from 1, where the variables start that
    /// have these labels.
    pub positions: Vec<u32>,
}

/// A record of type 7, whose data depends on its subtype.
#[derive(Debug)]
pub struct ExtensionRecord {
    subtype: Subtype,
    /// How many items its data has.
    pub count: usize,
    /// Never empty.
    pub data: Vec<u8>,
}

/// The extension records that have something ferry uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subtype {
    IntegerInfo,
    Display,
    LongNames,
    VeryLongStrings,
    Encoding,
    LongStringValueLabels,
    LongStringMissingValues,
}

impl Subtype {
    fn from_code(code: u32) -> Option<Self> {
        Some(match code {
            3 => Self::IntegerInfo,
            11 => Self::Display,
            13 => Self::LongNames,
            14 => Self::VeryLongStrings,
            20 => Self::Encoding,
            21 => Self::LongStringValueLabels,
            22 => Self::LongStringMissingValues,
            _ => return None,
        })
    }
}

/// Reads all records, up to where the data starts.
pub fn read_records<R: Read>(reader: &mut R, endian: Endian) -> Result<Records> {
    let mut records = Records::default();
    loop {
        match read_u32(reader, endian)? {
            VARIABLE => read_variable(reader, endian, &mut records.variables)?,
            VALUE_LABELS => {
                let labels = read_value_labels(reader, endian)?;
                records.value_labels.push(labels);
            }
            VALUE_LABEL_VARIABLES => {
                let n = read_u32(reader, endian)? as usize;
                skip(reader, n * 4)?;
            }
            DOCUMENT => {
                let n_lines = read_u32(reader, endian)? as usize;
                skip(reader, n_lines * 80)?;
            }
            EXTENSION => records.extensions.extend(read_extension(reader, endian)?),
            END => {
                let _filler = read_u32(reader, endian)?;
                return Ok(records);
            }
            unknown => {
                return Err(Error::Parse(format!("unknown SPSS record type {unknown}")));
            }
        }
    }
}

/// Reads a variable, or what continues the last of `variables`.
fn read_variable<R: Read>(
    reader: &mut R,
    endian: Endian,
    variables: &mut Vec<VariableRecord>,
) -> Result<()> {
    let typ = read_i32(reader, endian)?;
    let has_label = read_i32(reader, endian)? != 0;
    let n_missing = read_i32(reader, endian)?;
    let print_format = read_i32(reader, endian)?;
    let _write_format = read_i32(reader, endian)?;
    let name = read_array(reader)?;
    if !(-3..=3).contains(&n_missing) {
        return Err(Error::Parse(format!(
            "invalid number of missing values: {n_missing}"
        )));
    }

    let Ok(string_len) = usize::try_from(typ) else {
        let string = variables.last_mut().filter(|v| v.string_len > 0);
        let string = string
            .ok_or_else(|| Error::Parse("string continuation without base variable".to_string()))?;
        string.continuations += 1;
        // Some files repeat the string's label or missing values here.
        if has_label {
            let len = read_u32(reader, endian)? as usize;
            skip(reader, len.next_multiple_of(4))?;
        }
        return skip(reader, n_missing.unsigned_abs() as usize * 8);
    };
    // Longer strings are stored as several variables.
    if string_len > 255 {
        return Err(Error::Parse(format!(
            "string variable of {string_len} bytes"
        )));
    }

    let label = if has_label {
        let len = read_u32(reader, endian)? as usize;
        let mut label = read_bytes(reader, len.next_multiple_of(4))?;
        label.truncate(len);
        Some(label)
    } else {
        None
    };
    let missing_values = (0..n_missing.unsigned_abs())
        .map(|_| read_array(reader))
        .collect::<Result<_>>()?;
    variables.push(VariableRecord {
        name,
        string_len,
        print_format,
        label,
        missing_values,
        missing_range: n_missing < 0,
        continuations: 0,
    });
    Ok(())
}

/// Reads value labels, and the record after them, of the variables that have
/// them.
fn read_value_labels<R: Read>(reader: &mut R, endian: Endian) -> Result<ValueLabelsRecord> {
    let n_labels = read_u32(reader, endian)? as usize;
    let mut labels = Vec::with_capacity(capacity(n_labels));
    for _ in 0..n_labels {
        let value = read_array(reader)?;
        let [len] = read_array(reader)?;
        // With its length, a label takes a multiple of 8 bytes.
        let mut label = vec![0; (usize::from(len) + 1).next_multiple_of(8) - 1];
        reader.read_exact(&mut label)?;
        labels.push((value, label));
    }

    if read_u32(reader, endian)? != VALUE_LABEL_VARIABLES {
        return Err(Error::Parse(
            "invalid value label variables record".to_string(),
        ));
    }
    let n_variables = read_u32(reader, endian)? as usize;
    let mut positions = Vec::with_capacity(capacity(n_variables));
    for _ in 0..n_variables {
        positions.push(read_u32(reader, endian)?);
    }
    Ok(ValueLabelsRecord { labels, positions })
}

/// Reads an extension record: `None` if it has nothing of use.
fn read_extension<R: Read>(reader: &mut R, endian: Endian) -> Result<Option<ExtensionRecord>> {
    let subtype = Subtype::from_code(read_u32(reader, endian)?);
    let size = read_u32(reader, endian)? as usize;
    let count = read_u32(reader, endian)? as usize;
    let len = size * count;
    let Some(subtype) = subtype.filter(|_| len > 0) else {
        skip(reader, len)?;
        return Ok(None);
    };
    Ok(Some(ExtensionRecord {
        subtype,
        count,
        data: read_bytes(reader, len)?,
    }))
}

/// Skips `n` bytes by reading them, as a seek wouldn't notice the file's end
/// and would drop what the reader has buffered.
fn skip<R: Read>(reader: &mut R, n: usize) -> Result<()> {
    let mut buf = [0u8; 512];
    let mut remaining = n;
    while remaining > 0 {
        let chunk = remaining.min(buf.len());
        reader.read_exact(&mut buf[..chunk])?;
        remaining -= chunk;
    }
    Ok(())
}

fn read_array<R: Read, const N: usize>(reader: &mut R) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn read_u32<R: Read>(reader: &mut R, endian: Endian) -> Result<u32> {
    let bytes = read_array(reader)?;
    Ok(match endian {
        Endian::Little => u32::from_le_bytes(bytes),
        Endian::Big => u32::from_be_bytes(bytes),
    })
}

fn read_i32<R: Read>(reader: &mut R, endian: Endian) -> Result<i32> {
    read_u32(reader, endian).map(u32::cast_signed)
}
