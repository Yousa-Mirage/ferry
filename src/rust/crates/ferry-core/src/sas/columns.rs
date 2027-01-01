//! The columns of a SAS7BDAT file's data, and how their cells are decoded.

use crate::ScanOptions;
use crate::diagnostics::{DateTally, TextTally};
use crate::encoding::TextEncoding;
use crate::error::ReadResult;
use crate::output::{
    BatchDiagnostics, NumberLabels, OutputColumn, TextDecoder, append_text, missing_code_columns,
    select_columns,
};
use crate::sas::catalog::{CatalogKey, CatalogMap};
use crate::sas::constants::{
    DATE_FORMATS, DATETIME_FORMATS, SAS_EPOCH_OFFSET_DAYS, SECONDS_PER_DAY, TIME_FORMATS,
};
use crate::sas::types::{Column, ColumnType, Endian, Metadata};
use crate::sas::value::{decode_double, decode_missing_tag, decode_number, sas_offset_to_label};
use crate::sas::value_labels::catalog_format;
use crate::text_utils::{trim_padded_c_string, trim_trailing_pad};
use crate::times::{TimeKind, since_1970};
use arrow_array::builder::StringViewBuilder;
use arrow_array::types::Float64Type;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// What the numbers of a column stand for if its display format is `format`,
/// e.g. `DATE9.`, `DATETIME20.3` or `BEST12.`. The whole name of the format
/// has to match, as users can define formats of their own whose names start
/// like SAS's, e.g. `DAYSV`.
pub(crate) fn time_kind(format: &str) -> Option<TimeKind> {
    let format = format.trim().to_ascii_uppercase();
    let name = format.split('.').next().unwrap_or_default();
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
    if DATETIME_FORMATS.contains(&name) || name.starts_with("NLDATM") {
        Some(TimeKind::DateTime)
    } else if DATE_FORMATS.contains(&name) || name.starts_with("NLDATE") {
        Some(TimeKind::Date)
    } else if TIME_FORMATS.contains(&name) || name.starts_with("NLTIM") {
        Some(TimeKind::Time)
    } else {
        None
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

/// A SAS value counted as `kind` says. SAS counts days, without the fraction
/// a date may have, and seconds from 1960-01-01.
pub(crate) fn sas_time(kind: TimeKind, value: f64) -> f64 {
    let shift = |days: f64| f64::from(SAS_EPOCH_OFFSET_DAYS - skipped_leap_days(days));
    match kind {
        TimeKind::Date => value.floor() - shift(value.floor()),
        TimeKind::DateTime => {
            let day = SECONDS_PER_DAY as f64;
            since_1970(value, shift(value / day) * day)
        }
        TimeKind::Time | TimeKind::Duration => value,
    }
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
    // The sets of value labels in use, by the names of their formats: many
    // columns can have one.
    let mut number_sets = HashMap::new();
    let mut text_sets = HashMap::new();

    let mut columns = Vec::with_capacity(selected.len());
    for (&i, codes_name) in selected.iter().zip(codes) {
        let column = &metadata.columns[i];
        let set = catalog.and_then(|catalog| catalog_format(catalog, &column.format));
        let values = match column.col_type {
            ColumnType::Numeric => {
                let kind = time_kind(&column.format);
                // Labels apply to plain numbers, not e.g. to dates. Missing values
                // are null: labels of only these don't show.
                let set = set.filter(|(_, labels)| {
                    let is_missing = |key: &CatalogKey| matches!(key, CatalogKey::Missing(_));
                    kind.is_none() && !labels.iter().all(|(key, _)| is_missing(key))
                });
                let labels = set.map(|(name, labels)| {
                    let new = || Arc::new(number_labels(labels));
                    Arc::clone(number_sets.entry(name).or_insert_with(new))
                });
                let kind = kind.filter(|_| opts.convert_dates);
                number_column(i, column, endian, kind, labels)
            }
            ColumnType::Character => {
                let labels = set.map(|(name, labels)| {
                    let new = || Arc::new(text_labels(labels));
                    Arc::clone(text_sets.entry(name).or_insert_with(new))
                });
                let tally = {
                    let name = column.name.clone();
                    let encoding = metadata.encoding;
                    move |diagnostics: BatchDiagnostics| {
                        TextTally::new(diagnostics, i, &name, encoding)
                    }
                };
                text_column(
                    column,
                    metadata.encoding,
                    opts.missing_string_as_null,
                    labels,
                    tally,
                )
            }
        };
        columns.push(values.with_label(metadata.table[i].label.as_deref()));
        if let Some(codes_name) = codes_name {
            let field = field(column);
            let new_read =
                move || move |cell: &[u8]| decode_missing_tag(endian, cell).map(u64::from);
            let write = |offset: u64, _: &mut String, out: &mut StringViewBuilder| {
                out.append_value(sas_offset_to_label(offset as u8));
            };
            columns.push(OutputColumn::keyed(codes_name, field, new_read, write));
        }
    }
    Ok(columns)
}

fn field(column: &Column) -> Range<usize> {
    column.offset..column.offset + column.length
}

/// The labels of numbers in a set of a catalog. Those of missing values never
/// apply, as these values are null.
fn number_labels(labels: &[(CatalogKey, String)]) -> NumberLabels {
    let labels = labels.iter().filter_map(|(key, label)| match key {
        CatalogKey::Numeric(value) => Some((*value, label.clone())),
        _ => None,
    });
    labels.collect()
}

/// The labels of texts in a set of a catalog.
fn text_labels(labels: &[(CatalogKey, String)]) -> HashMap<String, String> {
    let labels = labels.iter().filter_map(|(key, label)| match key {
        CatalogKey::Text(value) => Some((value.clone(), label.clone())),
        _ => None,
    });
    labels.collect()
}

/// Column `i`, a numeric one, of dates or times of this `kind`, or of plain numbers. Of
/// these, those without a label are written out as text if there are `labels`.
fn number_column(
    i: usize,
    column: &Column,
    endian: Endian,
    kind: Option<TimeKind>,
    labels: Option<Arc<NumberLabels>>,
) -> OutputColumn {
    let name = column.name.as_str();
    let field = field(column);
    let read = move |cell: &[u8]| decode_number(endian, cell);
    match (kind, labels) {
        (Some(kind), _) => {
            let tally_name = column.name.clone();
            let new_tally =
                move |diagnostics: BatchDiagnostics| DateTally::new(diagnostics, i, &tally_name);
            time_column(name, field, kind, new_tally, read)
        }
        (None, None) if column.length == 8 && endian == Endian::Little => {
            OutputColumn::values::<Float64Type>(name, field, decode_double)
        }
        (None, None) => OutputColumn::values::<Float64Type>(name, field, read),
        (None, Some(labels)) => OutputColumn::labelled(name, field, labels, read),
    }
}

/// A column of dates or times of this `kind`, whose cells `read` reads;
/// `new_tally` is as for [`OutputColumn::dates`].
pub(crate) fn time_column(
    name: &str,
    field: Range<usize>,
    kind: TimeKind,
    new_tally: impl Fn(BatchDiagnostics) -> DateTally + Send + Sync + 'static,
    read: impl Fn(&[u8]) -> Option<f64> + Clone + Send + Sync + 'static,
) -> OutputColumn {
    if kind == TimeKind::Date {
        return OutputColumn::dates(name, field, new_tally, read, |days| {
            Some(sas_time(TimeKind::Date, days))
        });
    }
    OutputColumn::times(name, field, kind, move |cell| {
        read(cell).map(|value| sas_time(kind, value))
    })
}

fn text_column(
    column: &Column,
    encoding: TextEncoding,
    null_if_empty: bool,
    labels: Option<Arc<HashMap<String, String>>>,
    new_tally: impl Fn(BatchDiagnostics) -> TextTally + Send + Sync + 'static,
) -> OutputColumn {
    let name = column.name.as_str();
    OutputColumn::text(
        name,
        field(column),
        trim_trailing_pad,
        new_tally,
        move || {
            let mut text = TextDecoder::new(encoding);
            let labels = labels.clone();
            move |cell, out| {
                let value = text.decode(trim_padded_c_string(cell));
                let label = labels.as_ref().and_then(|labels| labels.get(value));
                append_text(value, label.map(String::as_str), null_if_empty, out);
                text.take_flaws()
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{TimeKind, sas_time, time_kind};

    /// Days from 1960-01-01 to 1970-01-01.
    const EPOCH: f64 = 3653.0;

    /// The days since 1970-01-01 of a SAS date.
    fn days(sas: f64) -> f64 {
        sas_time(TimeKind::Date, sas)
    }

    #[test]
    fn dates_far_in_the_future_are_not_taken_for_seconds() {
        assert_eq!(days(156_936.0), 156_936.0 - EPOCH);
        assert_eq!(days(200_000.0), 200_000.0 - EPOCH);
    }

    #[test]
    fn leap_days_sas_skips_are_added_from_1_march() {
        // Days since 1970-01-01 of 1 March 4000, 8000, 12000 and 16000, as R
        // counts them.
        let march_1 = [741_502.0, 2_202_472.0, 3_663_442.0, 5_124_412.0];
        for (skipped, day) in march_1.into_iter().enumerate() {
            let sas = day + EPOCH - (skipped + 1) as f64;
            assert_eq!(days(sas), day);
            // The day before is 28 February.
            assert_eq!(days(sas - 1.0), day - 2.0);
            let noon = sas_time(TimeKind::DateTime, (sas + 0.5) * 86_400.0);
            assert_eq!(noon, (day + 0.5) * 86_400.0);
        }
    }

    #[test]
    fn the_fraction_of_a_date_is_dropped() {
        assert_eq!(days(100.6), 100.0 - EPOCH);
        assert_eq!(days(-100.6), -101.0 - EPOCH);
    }

    #[test]
    fn formats_say_what_numbers_stand_for() {
        assert_eq!(time_kind("DATETIME20."), Some(TimeKind::DateTime));
        assert_eq!(time_kind("date9."), Some(TimeKind::Date));
        assert_eq!(time_kind("TIME8."), Some(TimeKind::Time));
        assert_eq!(time_kind("BEST12."), None);
        assert_eq!(time_kind("E8601DA10."), Some(TimeKind::Date));
        assert_eq!(time_kind("NLDATMW30."), Some(TimeKind::DateTime));
        assert_eq!(time_kind("MMSS8.2"), Some(TimeKind::Time));
        assert_eq!(time_kind(""), None);
    }

    #[test]
    fn formats_that_only_start_like_sas_formats_say_nothing() {
        for format in ["DAYSV", "DATEFMT5.", "TIMES2X.", "YEARS4.", "MONTHLY"] {
            assert_eq!(time_kind(format), None, "{format}");
        }
    }
}
