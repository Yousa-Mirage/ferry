//! The columns of a Stata file's data, and how their cells are decoded.

use crate::ScanOptions;
use crate::diagnostics::TextTally;
use crate::error::ReadResult;
use crate::output::{
    Batches, NumberLabels, OutputColumn, RowDecoder, TextDecoder, missing_code_columns,
    select_columns,
};
use crate::parallel::FixedRows;
use crate::source::ReadSource;
use crate::stata::dates::{
    StataTimeFormatKind, stata_date, stata_datetime, stata_datetime_with_leap_seconds,
    stata_time_format_kind,
};
use crate::stata::error::{Error, Result};
use crate::stata::io::read_tag;
use crate::stata::reader::StataReader;
use crate::stata::strl::{StoredRows, read_strls, strl_ref};
use crate::stata::types::{Endian, Metadata, NumericType, VarType};
use crate::stata::value::{
    MissingRules, missing_rules, offset_to_stata_label, read_f32, read_f32_tagged, read_f64,
    read_f64_tagged, read_i8, read_i8_tagged, read_i16, read_i16_tagged, read_i32, read_i32_tagged,
};
use crate::times::TimeKind;
use arrow_array::types::{Float32Type, Float64Type, Int8Type, Int16Type, Int32Type, Int64Type};
use std::collections::HashMap;
use std::io::{Seek, SeekFrom};
use std::ops::Range;
use std::sync::Arc;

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
    let strl_fields = selected
        .iter()
        .filter(|&&i| variables[i].var_type == VarType::StrL)
        .map(|&i| fields[i].clone())
        .collect::<Vec<_>>();
    let strls = Arc::new(read_strls(reader, rows, &strl_fields)?);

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
                            .map_or((0, 0), |cell| strl_ref(cell, endian, version));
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

#[cfg(test)]
mod tests {
    use super::str_bytes;

    #[test]
    fn strings_stop_at_nul_and_keep_trailing_spaces() {
        assert_eq!(str_bytes(b"ab\0x  "), b"ab");
        assert_eq!(str_bytes(b"ab  \0x"), b"ab  ");
        assert_eq!(str_bytes(b"ab"), b"ab");
    }
}
