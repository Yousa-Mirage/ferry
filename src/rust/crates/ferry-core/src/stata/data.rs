//! The columns of a Stata file's data, and how their cells are decoded.

use crate::ScanOptions;
use crate::diagnostics::{DateTally, TextFlaws, TextTally};
use crate::error::ReadResult;
use crate::output::{
    BatchDiagnostics, Batches, NumberLabels, OutputColumn, RowDecoder, TextDecoder,
    missing_code_columns, select_columns,
};
use crate::parallel::FixedRows;
use crate::source::ReadSource;
use crate::stata::dates::{
    StataTimeFormatKind, stata_date, stata_datetime, stata_datetime_with_leap_seconds,
    stata_time_format_kind,
};
use crate::stata::error::{Error, Result};
use crate::stata::io::read_tag;
use crate::stata::metadata::value_label_code;
use crate::stata::reader::StataReader;
use crate::stata::strl::{StoredRows, read_strls, strl_ref};
use crate::stata::types::{Endian, Metadata, NumericType, VarType};
use crate::stata::value::{
    MissingRules, missing_rules, offset_to_stata_label, read_f32, read_f32_tagged, read_f64,
    read_f64_tagged, read_i8, read_i8_tagged, read_i16, read_i16_tagged, read_i32, read_i32_tagged,
};
use crate::times::TimeKind;
use crate::variables::Code;
use arrow_array::builder::StringViewBuilder;
use arrow_array::types::{Float32Type, Float64Type, Int8Type, Int16Type, Int32Type, Int64Type};
use std::collections::HashMap;
use std::ffi::CStr;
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
        data_start = data_start.saturating_add(DATA_TAG.len() as u64);
    }
    let data = StoredRows {
        // Nothing has checked where the data is if no rows are read.
        start: data_start.saturating_add(rows.start as u64 * row_len as u64),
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
                let new_tally = move |_: BatchDiagnostics| tally();
                let values = OutputColumn::text(name, field, str_bytes, new_tally, move || {
                    let mut text = TextDecoder::new(encoding);
                    move |cell, out| {
                        match text.decode(str_bytes(cell)) {
                            "" if null_if_empty => out.append_null(),
                            value => out.append_value(value),
                        }
                        text.take_flaws()
                    }
                });
                columns.push(values.with_label(label));
            }
            VarType::StrL => {
                let texts = Arc::clone(&strls);
                let strls = Arc::clone(&strls);
                // Rows with the same text refer to the same strL.
                let new_read = move || {
                    let strls = Arc::clone(&strls);
                    let mut tally = tally();
                    move |cell: &[u8]| {
                        let key = <[u8; 8]>::try_from(cell)
                            .map_or((0, 0), |cell| strl_ref(cell, endian, version));
                        let Some(position) = strls.position(key) else {
                            tally.record_not_found();
                            return None;
                        };
                        let (text, malformed) = strls.get(position);
                        let flaws = TextFlaws {
                            invalid: *malformed,
                            after_nul: false,
                        };
                        tally.record(flaws, 1);
                        (!(null_if_empty && text.is_empty())).then_some(position as u64)
                    }
                };
                let values = OutputColumn::keyed(name, field, new_read, move |position, _, out| {
                    out.append_value(&texts.get(position as usize).0);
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
                    // Missing values are null: labels of only these don't show.
                    let is_missing =
                        |value| matches!(value_label_code(value, cell.rules), Code::Missing(_));
                    if !labels.is_empty() && labels.iter().all(|(v, _)| is_missing(*v)) {
                        return None;
                    }
                    let table = number_labels.entry(name).or_insert_with(|| {
                        let labels = labels.iter().map(|(v, l)| (f64::from(*v), l.clone()));
                        Arc::new(labels.collect())
                    });
                    Some(&*table)
                });
                let time = stata_time_format_kind(variable.format.as_deref(), &variable.var_type)
                    .filter(|_| !opts.times_as_numbers);
                let values = match (labels, time) {
                    (Some(labels), _) => labelled_column(name, field.clone(), cell, labels),
                    (None, Some(time)) => {
                        let diagnostics = metadata.diagnostics.clone();
                        let tally_name = name.to_string();
                        let new_tally = move |_: BatchDiagnostics| {
                            DateTally::new(diagnostics.as_ref(), i, &tally_name)
                        };
                        time_column(name, field.clone(), cell, time, new_tally)
                    }
                    (None, None) => number_column(name, field.clone(), cell, version),
                };
                columns.push(values.with_label(label));
                if let Some(codes_name) = codes_name {
                    let new_read = move || move |b: &[u8]| cell.missing_code(b).map(u64::from);
                    let write = |code: u64, _: &mut String, out: &mut StringViewBuilder| {
                        out.append_value(offset_to_stata_label(code as u8));
                    };
                    columns.push(OutputColumn::keyed(codes_name, field, new_read, write));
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
    OutputColumn::labelled(name, field, Arc::clone(labels), move |b| cell.read(b))
}

/// A column of dates or datetimes; `new_tally` is as for
/// [`OutputColumn::dates`].
fn time_column(
    name: &str,
    field: Range<usize>,
    cell: NumberCell,
    time: StataTimeFormatKind,
    new_tally: impl Fn(BatchDiagnostics) -> DateTally + Send + Sync + 'static,
) -> OutputColumn {
    match time {
        StataTimeFormatKind::Date(unit) => {
            let read = move |bytes: &[u8]| cell.read(bytes);
            OutputColumn::dates(name, field, new_tally, read, move |value| {
                stata_date(value, unit)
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
    CStr::from_bytes_until_nul(cell).map_or(cell, CStr::to_bytes)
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
