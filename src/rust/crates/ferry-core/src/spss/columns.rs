//! The columns of an SPSS file's data, and how their cells are decoded.

use crate::ScanOptions;
use crate::diagnostics::{DateTally, TextTally};
use crate::encoding::TextEncoding;
use crate::error::ReadResult;
use crate::output::{
    BatchDiagnostics, NumberLabels, OutputColumn, TextDecoder, append_number, append_text,
    missing_code_columns, select_columns,
};
use crate::spss::types::{
    ColumnPlan, Endian, Metadata, SAV_MISSING_DOUBLE, ValueLabelKey, ValueLabels, VarType,
};
use crate::spss::{spss_days, spss_time};
use crate::text_utils::trim_trailing_pad;
use crate::times::TimeKind;
use arrow_array::builder::StringViewBuilder;
use arrow_array::types::Float64Type;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

const SAV_LOWEST_DOUBLE: u64 = 0xFFEFFFFFFFFFFFFE;
const SAV_HIGHEST_DOUBLE: u64 = 0x7FEFFFFFFFFFFFFF;

/// The columns `opts` asks for, each followed by its column of missing codes
/// if it has one.
pub(crate) fn columns(
    metadata: &Metadata,
    endian: Endian,
    opts: &ScanOptions,
) -> ReadResult<Vec<OutputColumn>> {
    let variables = &metadata.variables;
    let names: Vec<&str> = variables.iter().map(|v| v.name.as_str()).collect();
    let selected = select_columns(&names, opts)?;
    let codes = missing_code_columns(&names, &selected, opts, |i| {
        let v = &variables[i];
        !opts.keep_user_missing
            && match v.var_type {
                VarType::Numeric => v.missing_range.is_some() || !v.missing_doubles.is_empty(),
                VarType::Str => !v.missing_strings.is_empty(),
            }
    })?;
    // The sets of value labels in use, by position: many variables can have one.
    let mut number_sets = HashMap::new();
    let mut text_sets = HashMap::new();

    let mut columns = Vec::with_capacity(selected.len());
    for (&i, codes_name) in selected.iter().zip(codes) {
        let variable = &variables[i];
        let label = metadata.table[i].label.as_deref();
        let set = variable
            .value_labels
            .filter(|_| opts.value_labels_as_strings);
        match variable.var_type {
            VarType::Numeric => {
                let cell = NumberCell::new(variable, endian, opts.keep_user_missing);
                let labels = set.map(|i| {
                    let new = || Arc::new(number_labels(&metadata.value_labels[i]));
                    &*number_sets.entry(i).or_insert_with(new)
                });
                let labels = labels.filter(|labels| labels.apply(|value| cell.is_null(value)));
                let kind = variable.time_kind.filter(|_| opts.convert_dates);
                let tally = {
                    let diagnostics = metadata.diagnostics.clone();
                    let name = variable.name.clone();
                    move |_: BatchDiagnostics| DateTally::new(diagnostics.as_ref(), i, &name)
                };
                let values = number_column(variable, cell.clone(), kind, labels, tally);
                columns.push(values.with_label(label));
                if let Some(codes_name) = codes_name {
                    columns.push(number_codes_column(codes_name, variable, cell));
                }
            }
            VarType::Str => {
                let cell = TextCell::new(variable, metadata.encoding, opts.keep_user_missing);
                let labels = set.map(|i| {
                    let new = || Arc::new(text_labels(&metadata.value_labels[i]));
                    Arc::clone(text_sets.entry(i).or_insert_with(new))
                });
                let tally = {
                    let diagnostics = metadata.diagnostics.clone();
                    let name = variable.name.clone();
                    let encoding = metadata.encoding;
                    move |_: BatchDiagnostics| {
                        TextTally::new(diagnostics.as_ref(), i, &name, encoding)
                    }
                };
                let null_if_empty = opts.missing_string_as_null;
                let values = text_column(variable, cell.clone(), labels, null_if_empty, tally);
                columns.push(values.with_label(label));
                if let Some(codes_name) = codes_name {
                    columns.push(text_codes_column(codes_name, variable, cell));
                }
            }
        }
    }
    Ok(columns)
}

fn field(variable: &ColumnPlan) -> Range<usize> {
    let start = variable.offset * 8;
    start..start + variable.width * 8
}

/// Whether `value` stands for no value in any variable.
#[inline]
fn is_system_missing(value: f64) -> bool {
    matches!(
        value.to_bits(),
        SAV_MISSING_DOUBLE | SAV_LOWEST_DOUBLE | SAV_HIGHEST_DOUBLE
    ) || value.is_nan()
}

/// [`NumberCell::value`] for little-endian files and variables without
/// user-defined missing values, which most are.
#[inline]
fn plain_number(cell: &[u8]) -> Option<f64> {
    const LOWEST: f64 = f64::from_bits(SAV_LOWEST_DOUBLE);
    let value = f64::from_le_bytes(*cell.first_chunk()?);
    // All that are system-missing are as far from zero as this, or NaN: one
    // comparison is enough for the others.
    if value.abs() < LOWEST.abs() {
        return Some(value);
    }
    (!is_system_missing(value)).then_some(value)
}

/// Reads the numbers of a variable, telling its missing values apart.
#[derive(Clone)]
struct NumberCell {
    endian: Endian,
    /// The variable's user-defined missing values.
    missing_values: Vec<f64>,
    missing_range: Option<(f64, f64)>,
}

impl NumberCell {
    fn new(variable: &ColumnPlan, endian: Endian, keep_user_missing: bool) -> Self {
        let (missing_values, missing_range) = if keep_user_missing {
            (Vec::new(), None)
        } else {
            (variable.missing_doubles.clone(), variable.missing_range)
        };
        Self {
            endian,
            missing_values,
            missing_range,
        }
    }

    /// The number of a cell, and whether the variable defines it as missing.
    /// `None` if it is system-missing.
    #[inline]
    fn read(&self, cell: &[u8]) -> Option<(f64, bool)> {
        let bytes: [u8; 8] = cell.get(..8)?.try_into().ok()?;
        let value = match self.endian {
            Endian::Little => f64::from_le_bytes(bytes),
            Endian::Big => f64::from_be_bytes(bytes),
        };
        self.classify(value)
    }

    /// `value`, and whether the variable defines it as missing. `None` if it is
    /// system-missing.
    #[inline]
    fn classify(&self, value: f64) -> Option<(f64, bool)> {
        if is_system_missing(value) {
            return None;
        }
        let in_range = self
            .missing_range
            .is_some_and(|(low, high)| low <= value && value <= high);
        Some((value, in_range || self.missing_values.contains(&value)))
    }

    /// Whether cells of `value` are null.
    fn is_null(&self, value: f64) -> bool {
        self.classify(value).is_none_or(|(_, missing)| missing)
    }

    /// Whether [`plain_number`] reads the same.
    fn is_plain(&self) -> bool {
        self.endian == Endian::Little
            && self.missing_range.is_none()
            && self.missing_values.is_empty()
    }

    /// The number of a cell, unless it is missing.
    #[inline]
    fn value(&self, cell: &[u8]) -> Option<f64> {
        self.read(cell)
            .and_then(|(value, missing)| (!missing).then_some(value))
    }

    /// The number of a cell the variable defines as missing.
    fn missing_code(&self, cell: &[u8]) -> Option<f64> {
        self.read(cell)
            .and_then(|(value, missing)| missing.then_some(value))
    }
}

/// A numeric column, of dates or times of this `kind` if there is one;
/// `new_tally` is as for [`OutputColumn::dates`].
fn number_column(
    variable: &ColumnPlan,
    cell: NumberCell,
    kind: Option<TimeKind>,
    labels: Option<&Arc<NumberLabels>>,
    new_tally: impl Fn(BatchDiagnostics) -> DateTally + Send + Sync + 'static,
) -> OutputColumn {
    let name = variable.name.as_str();
    let field = field(variable);
    if let Some(labels) = labels {
        return OutputColumn::labelled(name, field, Arc::clone(labels), move |b| cell.value(b));
    }
    match kind {
        Some(TimeKind::Date) => {
            let read = move |b: &[u8]| cell.value(b).map(spss_days);
            OutputColumn::dates(name, field, new_tally, read, |days| Some(days.floor()))
        }
        Some(kind) => OutputColumn::times(name, field, kind, move |b| {
            cell.value(b).map(|value| spss_time(kind, value))
        }),
        None if cell.is_plain() => OutputColumn::values::<Float64Type>(name, field, plain_number),
        None => OutputColumn::values::<Float64Type>(name, field, move |b| cell.value(b)),
    }
}

/// The column of the user-defined missing values `variable` has where it reads
/// as null: the numbers, not their labels, which several can share.
fn number_codes_column(name: String, variable: &ColumnPlan, cell: NumberCell) -> OutputColumn {
    let new_read = move || {
        let cell = cell.clone();
        move |bytes: &[u8]| cell.missing_code(bytes).map(f64::to_bits)
    };
    OutputColumn::keyed(name, field(variable), new_read, |value, buf, out| {
        append_number(f64::from_bits(value), buf, out);
    })
}

/// How the text of a variable is stored.
#[derive(Clone)]
struct TextCell {
    /// The declared length in bytes, at most the cell's.
    len: usize,
    encoding: TextEncoding,
    /// The variable's user-defined missing values.
    missing: Arc<HashSet<String>>,
}

impl TextCell {
    fn new(variable: &ColumnPlan, encoding: TextEncoding, keep_user_missing: bool) -> Self {
        let width = variable.width * 8;
        let missing = if keep_user_missing {
            HashSet::new()
        } else {
            variable.missing_strings.iter().cloned().collect()
        };
        Self {
            len: match variable.string_len {
                0 => width,
                len => len.min(width),
            },
            encoding,
            missing: Arc::new(missing),
        }
    }

    fn reader(&self) -> TextReader {
        TextReader {
            len: self.len,
            drop_nuls: self.encoding == TextEncoding::UTF_8,
            bytes: Vec::new(),
            text: TextDecoder::new(self.encoding),
        }
    }
}

/// Reads the text of a variable's cells in one batch.
struct TextReader {
    len: usize,
    /// Whether NUL bytes inside the text are dropped, as ReadStat does if it
    /// doesn't have to convert the text; otherwise they end it.
    drop_nuls: bool,
    /// The bytes of a text that isn't stored in one piece.
    bytes: Vec<u8>,
    text: TextDecoder,
}

impl TextReader {
    fn read<'a>(&'a mut self, cell: &'a [u8]) -> &'a str {
        let Self {
            len,
            drop_nuls,
            bytes,
            text,
        } = self;
        let stored = &cell[..(*len).min(cell.len())];
        if *len > 255 {
            join_segments(cell, *len, bytes);
            if *drop_nuls {
                bytes.retain(|&b| b != 0);
            }
        } else if *drop_nuls && stored.contains(&0) {
            bytes.clear();
            bytes.extend(stored.iter().filter(|&&b| b != 0));
        } else {
            let stored = text.up_to_nul(trim_trailing_pad(stored));
            return text.decode(stored);
        }
        let bytes = text.up_to_nul(trim_trailing_pad(bytes));
        text.decode(bytes)
    }
}

fn text_column(
    variable: &ColumnPlan,
    cell: TextCell,
    labels: Option<Arc<HashMap<String, String>>>,
    null_if_empty: bool,
    new_tally: impl Fn(BatchDiagnostics) -> TextTally + Send + Sync + 'static,
) -> OutputColumn {
    let name = variable.name.as_str();
    OutputColumn::text(
        name,
        field(variable),
        trim_trailing_pad,
        new_tally,
        move || {
            let mut reader = cell.reader();
            let missing = Arc::clone(&cell.missing);
            let labels = labels.clone();
            move |bytes, out: &mut StringViewBuilder| {
                let value = reader.read(bytes);
                if missing.contains(value) {
                    out.append_null();
                } else {
                    let label = labels.as_ref().and_then(|labels| labels.get(value));
                    append_text(value, label.map(String::as_str), null_if_empty, out);
                }
                reader.text.take_flaws()
            }
        },
    )
}

/// [`number_codes_column`] of a text variable.
fn text_codes_column(name: String, variable: &ColumnPlan, cell: TextCell) -> OutputColumn {
    // The variable's own column reports its malformed text.
    let new_tally = |_: BatchDiagnostics| TextTally::default();
    OutputColumn::text(
        name,
        field(variable),
        trim_trailing_pad,
        new_tally,
        move || {
            let mut reader = cell.reader();
            let missing = Arc::clone(&cell.missing);
            move |bytes, out: &mut StringViewBuilder| {
                let value = reader.read(bytes);
                if value.is_empty() || !missing.contains(value) {
                    out.append_null();
                } else {
                    out.append_value(value);
                }
                reader.text.take_flaws()
            }
        },
    )
}

pub(crate) fn number_labels(set: &ValueLabels) -> NumberLabels {
    let labels = set.iter().filter_map(|(key, label)| match key {
        ValueLabelKey::Double(value) => Some((*value, label.clone())),
        ValueLabelKey::Str(_) => None,
    });
    labels.collect()
}

fn text_labels(set: &ValueLabels) -> HashMap<String, String> {
    let labels = set.iter().filter_map(|(key, label)| match key {
        ValueLabelKey::Str(value) => Some((value.clone(), label.clone())),
        ValueLabelKey::Double(_) => None,
    });
    labels.collect()
}

/// Reconstruct a very-long string (255 payload bytes per 256-byte chunk), writing into a caller-provided buffer,
/// avoiding the per-row allocation. `out` is cleared before writing.
fn join_segments(buf: &[u8], declared_len: usize, out: &mut Vec<u8>) {
    out.clear();
    let target_len = declared_len.min(buf.len());
    if target_len <= 255 {
        out.extend_from_slice(&buf[..target_len]);
        return;
    }
    let mut row_offset = 0usize;
    while target_len.saturating_sub(out.len()) > 255 && row_offset + 255 <= buf.len() {
        out.extend_from_slice(&buf[row_offset..row_offset + 255]);
        row_offset += 256;
    }
    let remaining = target_len.saturating_sub(out.len());
    if remaining > 0 && row_offset + remaining <= buf.len() {
        out.extend_from_slice(&buf[row_offset..row_offset + remaining]);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A numeric variable at `offset` in the row.
    pub(crate) fn number(offset: usize) -> ColumnPlan {
        ColumnPlan {
            name: format!("V{offset}"),
            short_name: format!("V{offset}"),
            var_type: VarType::Numeric,
            width: 1,
            string_len: 0,
            time_kind: None,
            value_labels: None,
            offset,
            missing_range: None,
            missing_doubles: Vec::new(),
            missing_strings: Vec::new(),
        }
    }

    /// How `value` is read in a variable with these missing values: the number,
    /// and whether it is one of them.
    fn read(
        missing_doubles: &[f64],
        missing_range: Option<(f64, f64)>,
        value: f64,
    ) -> Option<(f64, bool)> {
        let variable = ColumnPlan {
            missing_doubles: missing_doubles.to_vec(),
            missing_range,
            ..number(0)
        };
        NumberCell::new(&variable, Endian::Little, false).read(&value.to_le_bytes())
    }

    #[test]
    fn a_range_of_missing_values_can_have_a_single_one_too() {
        for (value, missing) in [
            (0.9, false),
            (1.0, true),
            (2.5, true),
            (3.0, true),
            (3.1, false),
            (9.0, true),
        ] {
            let range = Some((1.0, 3.0));
            assert_eq!(read(&[9.0], range, value), Some((value, missing)));
        }
    }

    #[test]
    fn single_missing_values_are_no_range() {
        for (value, missing) in [(1.0, true), (2.0, false), (3.0, true)] {
            assert_eq!(read(&[1.0, 3.0], None, value), Some((value, missing)));
        }
    }

    #[test]
    fn a_system_missing_value_is_not_a_user_defined_one() {
        // `LO THRU 5`: the lowest value SPSS has is the double after the lowest.
        let range = Some((f64::MIN.next_up(), 5.0));
        assert_eq!(read(&[], range, f64::MIN), None);
        assert_eq!(read(&[], range, -1e300), Some((-1e300, true)));
    }

    #[test]
    fn plain_numbers_are_read_as_any_others() {
        let cell = NumberCell::new(&number(0), Endian::Little, false);
        assert!(cell.is_plain());
        // The largest doubles, of which some are system-missing, and NaNs.
        let largest = (0..5).map(|i| f64::MAX.to_bits() - i);
        let others = [0.0, 1.5, 1e300, 5e-324, f64::INFINITY, f64::NAN].map(f64::to_bits);
        for bits in largest.chain(others) {
            for bits in [bits, bits | 1 << 63] {
                let bytes = bits.to_le_bytes();
                let (read, expected) = (plain_number(&bytes), cell.value(&bytes));
                assert_eq!(
                    read.map(f64::to_bits),
                    expected.map(f64::to_bits),
                    "{bits:#x}"
                );
            }
        }
        for missing in [SAV_MISSING_DOUBLE, SAV_LOWEST_DOUBLE, SAV_HIGHEST_DOUBLE] {
            assert_eq!(plain_number(&missing.to_le_bytes()), None);
        }
        assert_eq!(plain_number(&[0; 7]), None);
    }

    #[test]
    fn zeros_are_the_same_missing_value() {
        for (missing, value) in [(0.0, -0.0), (-0.0, 0.0)] {
            assert_eq!(read(&[missing], None, value), Some((value, true)));
            let range = Some((missing, 1.0));
            assert_eq!(read(&[], range, value), Some((value, true)));
        }
    }

    #[test]
    fn numbers_of_big_endian_files_are_read() {
        let mut variable = number(0);
        variable.missing_doubles = vec![9.0];
        let cell = NumberCell::new(&variable, Endian::Big, false);
        assert_eq!(cell.value(&1.5f64.to_be_bytes()), Some(1.5));
        assert_eq!(cell.value(&9f64.to_be_bytes()), None);
        assert_eq!(cell.missing_code(&9f64.to_be_bytes()), Some(9.0));
    }
}
