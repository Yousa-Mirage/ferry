//! The columns of a Stata file's data, and how their cells are decoded.

use crate::diagnostics::TextTally;
use crate::output::{
    missing_code_columns, select_columns, Batches, NumberLabels, OutputColumn, ReadResult,
    RowDecoder, TextDecoder,
};
use crate::parallel::FixedRows;
use crate::source::{read_bytes, ReadSource};
use crate::stata::dates::{
    stata_date, stata_datetime, stata_datetime_with_leap_seconds, stata_time_format_kind,
    StataTimeFormatKind,
};
use crate::stata::error::{Error, Result};
use crate::stata::reader::StataReader;
use crate::stata::types::{Endian, Metadata, NumericType, VarType};
use crate::stata::value::{
    missing_rules, offset_to_stata_label, read_f32, read_f32_tagged, read_f64, read_f64_tagged,
    read_i16, read_i16_tagged, read_i32, read_i32_tagged, read_i8, read_i8_tagged, MissingRules,
};
use crate::times::TimeKind;
use crate::ScanOptions;
use arrow_array::types::{Float32Type, Float64Type, Int16Type, Int32Type, Int64Type, Int8Type};
use byteorder::ReadBytesExt;
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::sync::Arc;

/// The variable and the row a strL was first in, by which cells refer to it.
/// (0, 0) stands for an empty string, which isn't stored.
type StrlRef = (u32, u64);

/// A strL's text, and whether it had malformed bytes.
type Strl = (String, bool);

const DATA_TAG: &[u8] = b"<data>";

/// The rows `opts` asks for of the file `reader` has open.
pub(crate) fn batches(reader: &StataReader, opts: &ScanOptions) -> ReadResult<Batches> {
    let metadata = reader.metadata();
    let version = reader.header().version;
    let source = reader.source();
    let row_len = metadata
        .storage_widths
        .iter()
        .map(|w| usize::from(*w))
        .sum();
    let rows = opts.row_range(usize::try_from(metadata.row_count).unwrap_or(usize::MAX));

    let mut data_start = metadata.data_offset.ok_or(Error::MissingMetadata)?;
    if version >= 117 {
        check_data_tags(source.as_ref(), metadata, &rows, row_len)?;
        data_start += DATA_TAG.len() as u64;
    }
    let data = StoredRows {
        start: data_start + rows.start as u64 * row_len as u64,
        n: rows.len(),
        row_len,
    };
    let decoder = RowDecoder::new(columns(reader, opts, &data)?, row_len);
    let fixed = FixedRows {
        source,
        data_start,
        decoder,
    };
    Ok(fixed.batches(rows, opts.batch_rows(row_len), opts.thread_count()))
}

/// Check that the data starts and ends where the file says, if `rows` reaches
/// that far: a file that disagrees is damaged, or was cut off.
fn check_data_tags(
    source: &dyn ReadSource,
    metadata: &Metadata,
    rows: &Range<usize>,
    row_len: usize,
) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let start = metadata.data_offset.ok_or(Error::MissingMetadata)?;
    let mut reader = source.open_reader()?;
    if rows.start == 0 {
        reader.seek(SeekFrom::Start(start))?;
        read_tag(&mut reader, DATA_TAG)?;
    }
    if rows.end as u64 == metadata.row_count {
        let data_len = metadata.row_count.saturating_mul(row_len as u64);
        let end = start
            .saturating_add(DATA_TAG.len() as u64)
            .saturating_add(data_len);
        reader.seek(SeekFrom::Start(end))?;
        read_tag(&mut reader, b"</data>")?;
    }
    Ok(())
}

/// How the numbers of a column are stored.
#[derive(Clone, Copy)]
struct NumberCell {
    stored: NumericType,
    endian: Endian,
    rules: MissingRules,
}

impl NumberCell {
    fn read(self, cell: &[u8]) -> Option<f64> {
        let Self { endian, rules, .. } = self;
        match self.stored {
            NumericType::Byte => read_i8(cell, rules).map(f64::from),
            NumericType::Int => read_i16(cell, endian, rules).map(f64::from),
            NumericType::Long => read_i32(cell, endian, rules).map(f64::from),
            NumericType::Float => read_f32(cell, endian, rules).map(f64::from),
            NumericType::Double => read_f64(cell, endian, rules),
        }
    }

    /// Which extended missing value the cell is: 1 for `.a` to 26 for `.z`.
    fn missing_code(self, cell: &[u8]) -> Option<u8> {
        let Self { endian, rules, .. } = self;
        match self.stored {
            NumericType::Byte => read_i8_tagged(cell, rules).1,
            NumericType::Int => read_i16_tagged(cell, endian, rules).1,
            NumericType::Long => read_i32_tagged(cell, endian, rules).1,
            NumericType::Float => read_f32_tagged(cell, endian, rules).1,
            NumericType::Double => read_f64_tagged(cell, endian, rules).1,
        }
    }
}

/// Where the rows of a read are in the file.
struct StoredRows {
    start: u64,
    n: usize,
    row_len: usize,
}

/// The columns `opts` asks for, each followed by its column of missing codes
/// if it has one. `rows` are those they will be decoded from.
fn columns(
    reader: &StataReader,
    opts: &ScanOptions,
    rows: &StoredRows,
) -> ReadResult<Vec<OutputColumn>> {
    let metadata = reader.metadata();
    let version = reader.header().version;
    let endian = reader.header().endian;
    let variables = &metadata.variables;
    let names: Vec<&str> = variables.iter().map(|v| v.name.as_str()).collect();
    let selected = select_columns(&names, opts)?;
    let codes = missing_code_columns(&names, &selected, opts, |i| {
        matches!(variables[i].var_type, VarType::Numeric(_))
    })?;

    let mut fields: Vec<Range<usize>> = Vec::with_capacity(variables.len());
    for width in &metadata.storage_widths {
        let start = fields.last().map_or(0, |f| f.end);
        fields.push(start..start + usize::from(*width));
    }
    // Variables that share a set of value labels share its lookup table.
    let mut number_labels: HashMap<&str, Arc<NumberLabels>> = HashMap::new();
    let is_strl = |i: &usize| variables[*i].var_type == VarType::StrL;
    let strl_fields: Vec<Range<usize>> = selected
        .iter()
        .filter(|i| is_strl(i))
        .map(|&i| fields[i].clone())
        .collect();
    let strls = if strl_fields.is_empty() {
        HashMap::new()
    } else {
        let source = reader.source();
        // Finding out which strLs a read needs takes about as long as loading
        // as many, so it only pays off for less than half of them.
        let cells = strl_fields.len() as u64 * rows.n as u64;
        let all_cells = (0..variables.len()).filter(is_strl).count() as u64;
        let all_cells = all_cells.saturating_mul(metadata.row_count);
        let wanted = if cells <= all_cells / 2 {
            let source = source.as_ref();
            Some(strl_refs(source, rows, &strl_fields, endian, version)?)
        } else {
            None
        };
        load_strls(source.as_ref(), metadata, endian, version, wanted)?
    };
    let strls = Arc::new(strls);

    let mut columns = Vec::with_capacity(selected.len());
    for (&i, codes_name) in selected.iter().zip(codes) {
        let variable = &variables[i];
        let name = variable.name.as_str();
        let label = metadata.table[i].label.as_deref();
        let field = fields[i].clone();
        let null_if_empty = opts.missing_string_as_null;
        let tally = {
            let diagnostics = metadata.diagnostics.clone();
            let name = name.to_string();
            let encoding = metadata.encoding;
            move || TextTally::new(diagnostics.as_ref(), i, &name, encoding)
        };
        match variable.var_type {
            VarType::Str(_) => {
                let encoding = metadata.encoding;
                let values = OutputColumn::text(name, field, move || {
                    let mut text = TextDecoder::new(encoding, tally());
                    move |cell, out| match text.decode(str_bytes(cell)) {
                        "" if null_if_empty => out.append_null(),
                        value => out.append_value(value),
                    }
                });
                columns.push(values.with_label(label));
            }
            VarType::StrL => {
                let strls = Arc::clone(&strls);
                let values = OutputColumn::text(name, field, move || {
                    let strls = Arc::clone(&strls);
                    let mut tally = tally();
                    move |cell, out| {
                        let key = <[u8; 8]>::try_from(cell)
                            .map_or((0, 0), |cell| decode_strl_ref(cell, endian, version));
                        let value = match strls.get(&key) {
                            Some((value, malformed)) => {
                                tally.record_invalid(*malformed);
                                Some(value.as_str())
                            }
                            // What an empty string has.
                            None if key == (0, 0) => Some(""),
                            None => {
                                tally.record_not_found();
                                None
                            }
                        };
                        out.append_option(value.filter(|v| !(null_if_empty && v.is_empty())));
                    }
                });
                columns.push(values.with_label(label));
            }
            VarType::Numeric(stored) => {
                let cell = NumberCell {
                    stored,
                    endian,
                    rules: missing_rules(version),
                };
                let set = variable
                    .value_label_name
                    .as_ref()
                    .filter(|_| opts.value_labels_as_strings);
                let labels = set.and_then(|name| {
                    let labels = metadata.value_labels.get(name)?;
                    let table = number_labels.entry(name).or_insert_with(|| {
                        let labels = labels.iter().map(|(v, l)| (f64::from(*v), l.clone()));
                        Arc::new(labels.collect())
                    });
                    Some(&*table)
                });
                let time = stata_time_format_kind(variable.format.as_deref(), &variable.var_type);
                let values = match (labels, time) {
                    (Some(labels), _) => labelled_column(name, field.clone(), cell, labels),
                    (None, Some(time)) => time_column(name, field.clone(), cell, time),
                    (None, None) => number_column(name, field.clone(), cell, version),
                };
                columns.push(values.with_label(label));
                if let Some(codes_name) = codes_name {
                    columns.push(OutputColumn::text(codes_name, field, move || {
                        move |bytes, out| match cell.missing_code(bytes) {
                            Some(code) => out.append_value(offset_to_stata_label(code)),
                            None => out.append_null(),
                        }
                    }));
                }
            }
        }
    }
    Ok(columns)
}

/// A column read as its value labels, or its numbers where they have none.
fn labelled_column(
    name: &str,
    field: Range<usize>,
    cell: NumberCell,
    labels: &Arc<NumberLabels>,
) -> OutputColumn {
    let labels = Arc::clone(labels);
    OutputColumn::text(name, field, move || {
        let labels = Arc::clone(&labels);
        let mut buf = String::new();
        move |bytes, out| match cell.read(bytes) {
            Some(value) => labels.append(value, &mut buf, out),
            None => out.append_null(),
        }
    })
}

fn time_column(
    name: &str,
    field: Range<usize>,
    cell: NumberCell,
    time: StataTimeFormatKind,
) -> OutputColumn {
    match time {
        StataTimeFormatKind::Date(unit) => {
            OutputColumn::times(name, field, TimeKind::Date, move |bytes| {
                stata_date(cell.read(bytes)?, unit)
            })
        }
        StataTimeFormatKind::DateTime => {
            OutputColumn::times(name, field, TimeKind::DateTime, move |bytes| {
                cell.read(bytes).map(stata_datetime)
            })
        }
        StataTimeFormatKind::DateTimeWithLeapSeconds => {
            OutputColumn::times(name, field, TimeKind::DateTime, move |bytes| {
                cell.read(bytes).map(stata_datetime_with_leap_seconds)
            })
        }
    }
}

fn number_column(name: &str, field: Range<usize>, cell: NumberCell, version: u16) -> OutputColumn {
    let NumberCell {
        stored,
        endian,
        rules,
    } = cell;
    match stored {
        NumericType::Byte => {
            OutputColumn::values::<Int8Type>(name, field, move |b| read_i8(b, rules))
        }
        NumericType::Int => {
            OutputColumn::values::<Int16Type>(name, field, move |b| read_i16(b, endian, rules))
        }
        NumericType::Long if long_needs_int64(version) => {
            OutputColumn::values::<Int64Type>(name, field, move |b| {
                read_i32(b, endian, rules).map(i64::from)
            })
        }
        NumericType::Long => {
            OutputColumn::values::<Int32Type>(name, field, move |b| read_i32(b, endian, rules))
        }
        NumericType::Float => {
            OutputColumn::values::<Float32Type>(name, field, move |b| read_f32(b, endian, rules))
        }
        NumericType::Double => {
            OutputColumn::values::<Float64Type>(name, field, move |b| read_f64(b, endian, rules))
        }
    }
}

/// Before format 113, only the largest value of each integer type is
/// missing, so a `long` can hold -2147483648. R uses that number for
/// `NA_integer_`, so such columns are widened to Int64 to keep the value when
/// converted to R.
fn long_needs_int64(ds_format: u16) -> bool {
    ds_format < 113
}

/// The text of a `str#` cell: up to its first NUL. Stata pads with NULs, so
/// trailing spaces are data.
fn str_bytes(cell: &[u8]) -> &[u8] {
    let len = cell.iter().position(|&b| b == 0).unwrap_or(cell.len());
    &cell[..len]
}

fn read_tag<R: Read>(reader: &mut R, tag: &[u8]) -> Result<()> {
    let mut buf = vec![0u8; tag.len()];
    reader.read_exact(&mut buf)?;
    if buf != tag {
        return Err(Error::ParseError(format!(
            "expected tag {:?}, got {:?}",
            String::from_utf8_lossy(tag),
            String::from_utf8_lossy(&buf)
        )));
    }
    Ok(())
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
                refs.insert(decode_strl_ref(cell, endian, ds_format));
            }
        }
    }
    refs.remove(&(0, 0));
    Ok(refs)
}

/// The text of the `wanted` strLs of the file, or of all, by their references.
fn load_strls(
    source: &dyn ReadSource,
    metadata: &Metadata,
    endian: Endian,
    ds_format: u16,
    mut wanted: Option<HashSet<StrlRef>>,
) -> Result<HashMap<StrlRef, Strl>> {
    // Only the formats with strLs have a map with their offset.
    let strls_offset = metadata.strls_offset.ok_or(Error::MissingMetadata)?;
    let reader = &mut BufReader::with_capacity(1 << 20, source.open_reader()?);
    reader.seek(SeekFrom::Start(strls_offset))?;
    read_tag(reader, b"<strls>")?;

    let mut map = HashMap::new();
    while !wanted.as_ref().is_some_and(HashSet::is_empty) {
        let mut tag = [0u8; 3];
        reader.read_exact(&mut tag)?;
        if &tag == b"GSO" {
            let (key, data_type, len) = read_strl_header(reader, endian, ds_format)?;
            if len < 0 {
                return Err(Error::ParseError("negative strl length".to_string()));
            }
            // Text, or bytes that needn't be text, of which this reads what is
            // before the first NUL, like ReadStat.
            let is_text = matches!(data_type, 0x81 | 0x82);
            if wanted.as_mut().is_none_or(|refs| refs.remove(&key)) && is_text {
                let buf = read_bytes(reader, len as usize)?;
                let mut s = String::new();
                let had_errors = crate::text_utils::decode_field_into(
                    str_bytes(&buf),
                    metadata.encoding,
                    &mut s,
                );
                map.insert(key, (s, had_errors));
            } else {
                reader.seek_relative(i64::from(len))?;
            }
        } else if &tag == b"</s" {
            read_tag(reader, b"trls>")?;
            break;
        } else {
            return Err(Error::ParseError("invalid strls tag".to_string()));
        }
    }

    Ok(map)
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
fn decode_strl_ref(bytes: [u8; 8], endian: Endian, ds_format: u16) -> StrlRef {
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

fn read_u32_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<u32> {
    Ok(match endian {
        Endian::Little => reader.read_u32::<byteorder::LittleEndian>()?,
        Endian::Big => reader.read_u32::<byteorder::BigEndian>()?,
    })
}

fn read_u64_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<u64> {
    Ok(match endian {
        Endian::Little => reader.read_u64::<byteorder::LittleEndian>()?,
        Endian::Big => reader.read_u64::<byteorder::BigEndian>()?,
    })
}

fn read_i32_endian<R: Read>(reader: &mut R, endian: Endian) -> Result<i32> {
    Ok(match endian {
        Endian::Little => reader.read_i32::<byteorder::LittleEndian>()?,
        Endian::Big => reader.read_i32::<byteorder::BigEndian>()?,
    })
}

#[cfg(test)]
mod tests {
    use super::{decode_strl_ref, str_bytes};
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
            let got = decode_strl_ref(cell, endian, format);
            assert_eq!(got, (4, 1), "{endian:?} {format}");
        }
        // 119 allows v above 16 bits.
        let got = decode_strl_ref([0x01, 0x00, 0x01, 0, 0, 0, 0, 0x02], Endian::Big, 119);
        assert_eq!(got, (0x01_0001, 2));
    }

    #[test]
    fn strings_stop_at_nul_and_keep_trailing_spaces() {
        assert_eq!(str_bytes(b"ab\0x  "), b"ab");
        assert_eq!(str_bytes(b"ab  \0x"), b"ab  ");
        assert_eq!(str_bytes(b"ab"), b"ab");
    }
}
