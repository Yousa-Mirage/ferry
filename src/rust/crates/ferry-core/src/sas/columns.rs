//! The columns of a SAS7BDAT file's data, and how their cells are decoded.

use crate::diagnostics::InvalidTextTally;
use crate::output::{
    missing_code_columns, select_columns, NumberLabels, OutputColumn, ReadResult, TextDecoder,
};
use crate::sas::catalog::{CatalogKey, CatalogMap};
use crate::sas::constants::{
    DATETIME_FORMATS, DATE_FORMATS, SAS_EPOCH_OFFSET_DAYS, SECONDS_PER_DAY, TIME_FORMATS,
};
use crate::sas::encoding::get_encoding;
use crate::sas::types::{Column, ColumnType, Endian, Metadata};
use crate::sas::value::{decode_missing_tag, decode_number, sas_offset_to_label};
use crate::sas::value_labels::catalog_format;
use crate::text_utils::trim_padded_c_string;
use crate::ScanOptions;
use arrow_array::types::{Date32Type, Float64Type, Time64NanosecondType, TimestampMicrosecondType};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// What the numbers of a column stand for, if its display format says so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimeKind {
    Date,
    DateTime,
    Time,
}

impl TimeKind {
    /// What `format`, e.g. `DATE9.`, `DATETIME20.3` or `BEST12.`, displays.
    /// Its whole name has to match, as users can define formats of their own
    /// whose names start like SAS's, e.g. `DAYSV`.
    pub(crate) fn of_format(format: &str) -> Option<Self> {
        let format = format.trim().to_ascii_uppercase();
        let name = format.split('.').next().unwrap_or_default();
        let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
        if DATETIME_FORMATS.contains(&name) || name.starts_with("NLDATM") {
            Some(Self::DateTime)
        } else if DATE_FORMATS.contains(&name) || name.starts_with("NLDATE") {
            Some(Self::Date)
        } else if TIME_FORMATS.contains(&name) || name.starts_with("NLTIM") {
            Some(Self::Time)
        } else {
            None
        }
    }
}

/// The leap days of the Gregorian calendar before `days`, a SAS day count
/// since 1960-01-01, that SAS skips: it has no 29 February in the years 4000
/// and 8000 (nor 12000 and 16000, the last before SAS's largest date).
fn skipped_leap_days(days: f64) -> i32 {
    /// 1 March of these years, as SAS counts days.
    const MARCH_1: [f64; 4] = [745_154.0, 2_206_123.0, 3_667_092.0, 5_128_061.0];
    MARCH_1.iter().take_while(|&&first| days >= first).count() as i32
}

/// SAS date (days since 1960-01-01) → days since 1970-01-01, without the
/// fraction of a day it may have.
pub(crate) fn sas_date_to_days(days: f64) -> i32 {
    let days = days.floor();
    (days as i32).saturating_add(skipped_leap_days(days) - SAS_EPOCH_OFFSET_DAYS)
}

/// SAS datetime (seconds since 1960-01-01) → microseconds since 1970-01-01.
pub(crate) fn sas_datetime_to_micros(seconds: f64) -> i64 {
    let days = skipped_leap_days(seconds / SECONDS_PER_DAY as f64) - SAS_EPOCH_OFFSET_DAYS;
    let unix_seconds = seconds + days as f64 * SECONDS_PER_DAY as f64;
    (unix_seconds * 1_000_000.0).round() as i64
}

/// SAS time (seconds since midnight) → nanoseconds.
pub(crate) fn sas_time_to_nanos(seconds: f64) -> i64 {
    (seconds * 1_000_000_000.0).round() as i64
}

/// The columns `opts` asks for, each followed by its column of missing codes
/// if it has one.
pub(crate) fn columns(
    metadata: &Metadata,
    endian: Endian,
    catalog: Option<&CatalogMap>,
    opts: &ScanOptions,
) -> ReadResult<Vec<OutputColumn>> {
    let names: Vec<&str> = metadata.columns.iter().map(|c| c.name.as_str()).collect();
    let selected = select_columns(&names, opts)?;
    let codes = missing_code_columns(&names, &selected, opts, |i| {
        metadata.columns[i].col_type == ColumnType::Numeric
    })?;
    let catalog = catalog.filter(|_| opts.value_labels_as_strings);

    let mut columns = Vec::with_capacity(selected.len());
    for (&i, codes_name) in selected.iter().zip(codes) {
        let column = &metadata.columns[i];
        let labels = catalog.and_then(|catalog| catalog_format(catalog, &column.format));
        columns.push(match column.col_type {
            ColumnType::Numeric => number_column(column, endian, labels),
            ColumnType::Character => {
                let tally = {
                    let diagnostics = metadata.diagnostics.clone();
                    let name = column.name.clone();
                    let encoding = get_encoding(metadata.encoding_byte);
                    move || InvalidTextTally::new(diagnostics.as_ref(), i, &name, encoding)
                };
                text_column(
                    column,
                    metadata.encoding_byte,
                    opts.missing_string_as_null,
                    labels,
                    tally,
                )
            }
        });
        if let Some(codes_name) = codes_name {
            columns.push(OutputColumn::text(codes_name, field(column), move || {
                move |cell, out| match decode_missing_tag(endian, cell) {
                    Some(offset) => out.append_value(sas_offset_to_label(offset)),
                    None => out.append_null(),
                }
            }));
        }
    }
    Ok(columns)
}

fn field(column: &Column) -> Range<usize> {
    column.offset..column.offset + column.length
}

/// A numeric column. The labels of a catalog apply to plain numbers, not e.g.
/// to dates; values without one are written out as text.
fn number_column(
    column: &Column,
    endian: Endian,
    labels: Option<&[(CatalogKey, String)]>,
) -> OutputColumn {
    let name = column.name.as_str();
    let field = field(column);
    let read = move |cell: &[u8]| decode_number(endian, cell);
    match (TimeKind::of_format(&column.format), labels) {
        (Some(TimeKind::Date), _) => {
            OutputColumn::values::<Date32Type>(name, field, move |b| read(b).map(sas_date_to_days))
        }
        (Some(TimeKind::DateTime), _) => {
            OutputColumn::values::<TimestampMicrosecondType>(name, field, move |b| {
                read(b).map(sas_datetime_to_micros)
            })
        }
        (Some(TimeKind::Time), _) => {
            OutputColumn::values::<Time64NanosecondType>(name, field, move |b| {
                read(b).map(sas_time_to_nanos)
            })
        }
        (None, None) => OutputColumn::values::<Float64Type>(name, field, read),
        (None, Some(labels)) => {
            // Labels of missing values never apply: those values are null.
            let labels = labels.iter().filter_map(|(key, label)| match key {
                CatalogKey::Numeric(v) => Some((*v, label.clone())),
                _ => None,
            });
            let labels: Arc<NumberLabels> = Arc::new(labels.collect());
            OutputColumn::text(name, field, move || {
                let labels = Arc::clone(&labels);
                let mut buf = String::new();
                move |cell, out| match read(cell) {
                    Some(value) => labels.append(value, &mut buf, out),
                    None => out.append_null(),
                }
            })
        }
    }
}

fn text_column(
    column: &Column,
    encoding_byte: u8,
    null_if_empty: bool,
    labels: Option<&[(CatalogKey, String)]>,
    tally: impl Fn() -> InvalidTextTally + Send + Sync + 'static,
) -> OutputColumn {
    let labels: Option<Arc<HashMap<String, String>>> = labels.map(|labels| {
        let labels = labels.iter().filter_map(|(key, label)| match key {
            CatalogKey::Text(value) => Some((value.clone(), label.clone())),
            _ => None,
        });
        Arc::new(labels.collect())
    });
    OutputColumn::text(column.name.as_str(), field(column), move || {
        let mut text = SasText {
            latin1: (encoding_byte == LATIN1).then(String::new),
            decoder: TextDecoder::new(get_encoding(encoding_byte), tally()),
        };
        let labels = labels.clone();
        move |cell, out| match text.decode(trim_padded_c_string(cell)) {
            "" if null_if_empty => out.append_null(),
            value => {
                let label = labels.as_ref().and_then(|labels| labels.get(value));
                out.append_value(label.map_or(value, String::as_str));
            }
        }
    })
}

/// SAS's code for ISO-8859-1.
const LATIN1: u8 = 29;

/// Decodes the text of a column. ISO-8859-1 is decoded here, as `encoding_rs`
/// takes it for Windows-1252.
struct SasText {
    /// The text last decoded, in an ISO-8859-1 file.
    latin1: Option<String>,
    decoder: TextDecoder,
}

impl SasText {
    fn decode<'a>(&'a mut self, bytes: &'a [u8]) -> &'a str {
        match &mut self.latin1 {
            Some(text) if !bytes.is_ascii() => {
                text.clear();
                // Each byte is the code point U+0000..U+00FF.
                text.extend(bytes.iter().map(|&b| char::from(b)));
                text
            }
            _ => self.decoder.decode(bytes),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{sas_date_to_days, TimeKind};
    use crate::sas::constants::SAS_EPOCH_OFFSET_DAYS;

    #[test]
    fn dates_far_in_the_future_are_not_taken_for_seconds() {
        assert_eq!(sas_date_to_days(156_936.0), 156_936 - SAS_EPOCH_OFFSET_DAYS);
        assert_eq!(sas_date_to_days(200_000.0), 200_000 - SAS_EPOCH_OFFSET_DAYS);
    }

    #[test]
    fn leap_days_sas_skips_are_added_from_1_march() {
        // Days since 1970-01-01 of 1 March 4000, 8000, 12000 and 16000, as R
        // counts them.
        let march_1 = [741_502, 2_202_472, 3_663_442, 5_124_412];
        for (skipped, day) in march_1.into_iter().enumerate() {
            let sas = f64::from(day + SAS_EPOCH_OFFSET_DAYS) - (skipped + 1) as f64;
            assert_eq!(sas_date_to_days(sas), day);
            // The day before is 28 February.
            assert_eq!(sas_date_to_days(sas - 1.0), day - 2);
        }
    }

    #[test]
    fn the_fraction_of_a_date_is_dropped() {
        assert_eq!(sas_date_to_days(100.6), 100 - SAS_EPOCH_OFFSET_DAYS);
        assert_eq!(sas_date_to_days(-100.6), -101 - SAS_EPOCH_OFFSET_DAYS);
    }

    #[test]
    fn formats_say_what_numbers_stand_for() {
        assert_eq!(TimeKind::of_format("DATETIME20."), Some(TimeKind::DateTime));
        assert_eq!(TimeKind::of_format("date9."), Some(TimeKind::Date));
        assert_eq!(TimeKind::of_format("TIME8."), Some(TimeKind::Time));
        assert_eq!(TimeKind::of_format("BEST12."), None);
        assert_eq!(TimeKind::of_format("E8601DA10."), Some(TimeKind::Date));
        assert_eq!(TimeKind::of_format("NLDATMW30."), Some(TimeKind::DateTime));
        assert_eq!(TimeKind::of_format("MMSS8.2"), Some(TimeKind::Time));
        assert_eq!(TimeKind::of_format(""), None);
    }

    #[test]
    fn formats_that_only_start_like_sas_formats_say_nothing() {
        for format in ["DAYSV", "DATEFMT5.", "TIMES2X.", "YEARS4.", "MONTHLY"] {
            assert_eq!(TimeKind::of_format(format), None, "{format}");
        }
    }
}
