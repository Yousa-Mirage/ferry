//! The data of a read as an Arrow stream, for R packages that use Arrow data.
//!
//! All of it is decoded before R gets the stream, an `ArrowArrayStream` of the
//! Arrow C stream interface: so what is wrong with the file is known by then,
//! and nothing can fail, or call R, while another package takes the batches.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use arrow_array::cast::AsArray;
use arrow_array::ffi_stream::FFI_ArrowArrayStream;
use arrow_array::types::{
    ArrowPrimitiveType, Date32Type, DurationMicrosecondType, Float64Type, Time64MicrosecondType,
    TimestampMicrosecondType, UInt32Type,
};
use arrow_array::{
    Array, ArrayRef, DictionaryArray, PrimitiveArray, RecordBatch, RecordBatchIterator,
    RecordBatchOptions, StringViewArray,
};
use arrow_schema::ffi::FFI_ArrowSchema;
use arrow_schema::{ArrowError, DataType, Field, Schema, TimeUnit};
use ferry_core::{Batches, TimeKind, label_of_field};
use rayon::prelude::*;
use savvy::{OwnedListSexp, OwnedRealSexp, Sexp};

use crate::error::Failure;
use crate::interrupts::Interrupts;
use crate::merge::MergedColumn;

/// The key of a variable's label in the metadata of its field.
const LABEL_KEY: &str = "label";

/// Batches of fewer rows than this are merged, unless there is only one. Those
/// of files with fewer than about 8,000 columns have more, and don't have to be
/// copied.
const SMALL_BATCH: usize = 500;

/// The most rows of a merged batch, unless `threads` small ones have more.
const MERGED_BATCH: usize = 1 << 16;

const MICROS_PER_SECOND: i64 = 1_000_000;
const MICROS_PER_DAY: i64 = 86_400 * MICROS_PER_SECOND;

/// Write the rows of `batches` as a stream into the empty `ArrowArrayStream` at
/// the address `stream`. Its columns are called `names`, if given. Up to
/// `threads` batches are converted at a time. Errors after one of `interrupts`.
///
/// Returns a list of `lost`: how many times of each column became null, as Arrow
/// has no such value.
pub fn export_stream(
    batches: Batches,
    threads: usize,
    names: Option<&[String]>,
    stream: &str,
    interrupts: &Interrupts,
) -> Result<Sexp, Failure> {
    let columns = ArrowColumns::new(&batches.schema(), names)?;
    let row_count = batches.row_count();
    let batches = batches.map(|batch| {
        interrupts.check()?;
        Ok(batch?)
    });
    let batches = columns.convert_all(batches, row_count, threads)?;

    let lost: Vec<f64> = columns
        .lost
        .iter()
        .map(|n| n.load(Ordering::Relaxed) as f64)
        .collect();
    let mut out = OwnedListSexp::new(1, true)?;
    out.set_name_and_value(0, "lost", OwnedRealSexp::try_from_slice(lost)?)?;

    let batches = RecordBatchIterator::new(batches.into_iter().map(Ok), columns.schema);
    let exported = FFI_ArrowArrayStream::new(Box::new(batches));
    let address = parse_address(stream)?;
    // SAFETY: R has just had nanoarrow allocate an `ArrowArrayStream` there. It
    // is empty, so that there is nothing to drop.
    unsafe { std::ptr::write(address as *mut FFI_ArrowArrayStream, exported) };
    Ok(out.into())
}

/// Only what no file should cause.
fn as_bug(e: ArrowError) -> Failure {
    Failure::Bug(e.to_string())
}

/// An address as `nanoarrow_pointer_addr_chr()` gives it.
fn parse_address(address: &str) -> Result<usize, Failure> {
    match address.parse() {
        Ok(address) if address != 0 => Ok(address),
        _ => Err(Failure::Bug(format!("invalid address {address:?}"))),
    }
}

/// The columns of a stream.
struct ArrowColumns {
    schema: Arc<Schema>,
    /// What each holds, if it is times.
    kinds: Vec<Option<TimeKind>>,
    /// How many times of each became null.
    lost: Vec<AtomicUsize>,
}

impl ArrowColumns {
    /// Those of a read's `schema`, called `names` if given.
    fn new(schema: &Schema, names: Option<&[String]>) -> Result<Self, Failure> {
        let fields = schema.fields();
        if names.is_some_and(|names| names.len() != fields.len()) {
            return Err(Failure::Bug("there isn't a name per column".to_string()));
        }
        let kinds: Vec<_> = fields.iter().map(|f| TimeKind::of_field(f)).collect();
        let fields: Vec<Field> = fields
            .iter()
            .zip(&kinds)
            .enumerate()
            .map(|(i, (field, kind))| {
                let name = names.map_or(field.name(), |names| &names[i]);
                let mut out = Field::new(name, arrow_type(field, *kind), true);
                if let Some(label) = label_of_field(field) {
                    let metadata = out.metadata_mut();
                    metadata.insert(LABEL_KEY.to_string(), label.to_string());
                }
                out
            })
            .collect();
        let schema = Schema::new(fields);
        // It is exported when the stream is used, which should not fail then.
        FFI_ArrowSchema::try_from(&schema).map_err(as_bug)?;
        Ok(Self {
            schema: Arc::new(schema),
            lost: kinds.iter().map(|_| AtomicUsize::new(0)).collect(),
            kinds,
        })
    }

    /// All `batches`, which have `row_count` rows if that is known, as those of
    /// the stream. Up to `threads` are held at a time besides them.
    fn convert_all(
        &self,
        mut batches: impl Iterator<Item = Result<RecordBatch, Failure>>,
        row_count: Option<usize>,
        threads: usize,
    ) -> Result<Vec<RecordBatch>, Failure> {
        let threads = threads.max(1);
        let Some(first) = batches.next().transpose()? else {
            return Ok(Vec::new());
        };
        let mut batches = batches.peekable();
        // All but the last have as many rows as the first.
        let merge = first.num_rows() < SMALL_BATCH && batches.peek().is_some();
        let mut batches = std::iter::once(Ok(first)).chain(batches);

        let mut converted = Vec::new();
        let mut merged: Option<MergedBatch> = None;
        let mut rows_left = row_count.unwrap_or(0);
        loop {
            let group: Vec<RecordBatch> =
                batches.by_ref().take(threads).collect::<Result<_, _>>()?;
            if group.is_empty() {
                break;
            }
            if !merge {
                converted.extend(self.convert_group(group).map_err(as_bug)?);
                continue;
            }
            let rows: usize = group.iter().map(RecordBatch::num_rows).sum();
            if let Some(full) = merged.take_if(|merged| merged.rows + rows > MERGED_BATCH) {
                converted.push(self.finish(full).map_err(as_bug)?);
            }
            let merged = match &mut merged {
                Some(merged) => merged,
                None => {
                    let rows = rows_left.min(MERGED_BATCH);
                    merged.insert(MergedBatch::new(&self.schema, rows).map_err(as_bug)?)
                }
            };
            self.merge_group(group, merged, threads);
            rows_left = rows_left.saturating_sub(rows);
        }
        if let Some(merged) = merged {
            converted.push(self.finish(merged).map_err(as_bug)?);
        }
        Ok(converted)
    }

    /// Each of `group` as a batch of the stream, all at the same time.
    fn convert_group(&self, group: Vec<RecordBatch>) -> Result<Vec<RecordBatch>, ArrowError> {
        group
            .into_par_iter()
            .map(|batch| self.convert(&batch))
            .collect()
    }

    /// Append the rows of `group` to `merged`, on up to `threads` threads.
    fn merge_group(&self, group: Vec<RecordBatch>, merged: &mut MergedBatch, threads: usize) {
        let mut columns: Vec<Vec<ArrayRef>> = vec![Vec::new(); merged.columns.len()];
        for batch in group {
            let (_, arrays, rows) = batch.into_parts();
            merged.rows += rows;
            for (column, array) in columns.iter_mut().zip(arrays) {
                column.push(array);
            }
        }
        let per_thread = columns.len().div_ceil(threads).max(1);
        merged
            .columns
            .par_iter_mut()
            .zip(columns)
            .enumerate()
            .with_min_len(per_thread)
            .for_each(|(i, (merged, arrays))| {
                for array in arrays {
                    if array.as_dictionary_opt::<UInt32Type>().is_some() {
                        merged.push(&array);
                    } else {
                        merged.push(&self.convert_numbers(i, array));
                    }
                }
            });
    }

    fn finish(&self, merged: MergedBatch) -> Result<RecordBatch, ArrowError> {
        let columns = merged.columns.into_iter().map(MergedColumn::finish);
        self.batch(columns.collect(), merged.rows)
    }

    fn convert(&self, batch: &RecordBatch) -> Result<RecordBatch, ArrowError> {
        let columns = batch.columns().iter().enumerate().map(|(i, column)| {
            match column.as_dictionary_opt::<UInt32Type>() {
                Some(text) => Arc::new(plain_text(text)),
                None => self.convert_numbers(i, Arc::clone(column)),
            }
        });
        self.batch(columns.collect(), batch.num_rows())
    }

    /// Column `i` of a batch, which isn't text.
    fn convert_numbers(&self, i: usize, column: ArrayRef) -> ArrayRef {
        let Some(kind) = self.kinds[i] else {
            return column;
        };
        let (column, lost) = times(&column, kind);
        self.lost[i].fetch_add(lost, Ordering::Relaxed);
        column
    }

    fn batch(&self, columns: Vec<ArrayRef>, rows: usize) -> Result<RecordBatch, ArrowError> {
        let options = RecordBatchOptions::new().with_row_count(Some(rows));
        RecordBatch::try_new_with_options(Arc::clone(&self.schema), columns, &options)
    }
}

/// Batches that are being merged into one.
struct MergedBatch {
    columns: Vec<MergedColumn>,
    rows: usize,
}

impl MergedBatch {
    /// With columns as in `schema`, that of the stream, and memory for `rows`.
    fn new(schema: &Schema, rows: usize) -> Result<Self, ArrowError> {
        let fields = schema.fields().iter();
        let columns = fields.map(|field| MergedColumn::new(field.data_type(), rows));
        Ok(Self {
            columns: columns.collect::<Result<_, _>>()?,
            rows: 0,
        })
    }
}

/// The type of the column in the stream that `field` of a read, which holds
/// `kind`, becomes.
fn arrow_type(field: &Field, kind: Option<TimeKind>) -> DataType {
    match (kind, field.data_type()) {
        (Some(TimeKind::Date), _) => DataType::Date32,
        // In UTC, as in the data frames.
        (Some(TimeKind::DateTime), _) => {
            DataType::Timestamp(TimeUnit::Microsecond, Some("UTC".into()))
        }
        (Some(TimeKind::Time), _) => DataType::Time64(TimeUnit::Microsecond),
        (Some(TimeKind::Duration), _) => DataType::Duration(TimeUnit::Microsecond),
        (None, DataType::Dictionary(_, text)) => text.as_ref().clone(),
        (None, other) => other.clone(),
    }
}

/// The text of each cell. Batches have dictionaries of their own, which not
/// every package can join. The bytes of the text aren't copied.
fn plain_text(column: &DictionaryArray<UInt32Type>) -> StringViewArray {
    let texts = column.values().as_string_view();
    let views = texts.views();
    let of_cells: Vec<u128> = column
        .keys()
        .values()
        .iter()
        // Null cells can have a key that no text has. 0 is the empty text.
        .map(|&key| views.get(key as usize).copied().unwrap_or(0))
        .collect();
    let buffers = Arc::clone(texts.data_buffers());
    // SAFETY: every view is one of `texts`, which has the same buffers, or that
    // of the empty text, and there are as many as `column` has cells.
    unsafe { StringViewArray::new_unchecked(of_cells.into(), buffers, column.logical_nulls()) }
}

/// A column of `kind`, and how many of its values became null as Arrow doesn't
/// have them.
fn times(column: &ArrayRef, kind: TimeKind) -> (ArrayRef, usize) {
    let column = column.as_primitive::<Float64Type>();
    match kind {
        TimeKind::Date => cast::<Date32Type>(column, |days| {
            let whole = days as i32;
            (f64::from(whole) == days).then_some(whole)
        }),
        TimeKind::DateTime => {
            let (column, lost) = cast_to::<TimestampMicrosecondType>(column, micros);
            (Arc::new(column.with_timezone("UTC")), lost)
        }
        TimeKind::Time => cast::<Time64MicrosecondType>(column, |seconds| {
            micros(seconds).filter(|micros| (0..MICROS_PER_DAY).contains(micros))
        }),
        TimeKind::Duration => cast::<DurationMicrosecondType>(column, micros),
    }
}

/// `seconds` to the nearest microsecond, or `None` if there are too many. Large
/// ones have no digits left for microseconds once multiplied, so that whole
/// seconds are kept apart.
fn micros(seconds: f64) -> Option<i64> {
    let whole = seconds.floor();
    // Also of infinity and NaN.
    if whole.is_nan() || whole.abs() >= i64::MAX as f64 {
        return None;
    }
    let part = ((seconds - whole) * MICROS_PER_SECOND as f64).round();
    (whole as i64)
        .checked_mul(MICROS_PER_SECOND)?
        .checked_add(part as i64)
}

fn cast<T: ArrowPrimitiveType>(
    column: &PrimitiveArray<Float64Type>,
    convert: impl Fn(f64) -> Option<T::Native>,
) -> (ArrayRef, usize) {
    let (column, lost) = cast_to::<T>(column, convert);
    (Arc::new(column), lost)
}

/// `column` with each value converted, and how many `convert` has no value for,
/// which are null.
fn cast_to<T: ArrowPrimitiveType>(
    column: &PrimitiveArray<Float64Type>,
    convert: impl Fn(f64) -> Option<T::Native>,
) -> (PrimitiveArray<T>, usize) {
    let converted: PrimitiveArray<T> = column.iter().map(|v| v.and_then(&convert)).collect();
    let lost = converted.null_count() - column.null_count();
    (converted, lost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::{Float64Array, Int16Array, UInt32Array};
    use std::ops::Range;

    fn seconds(values: &[f64]) -> ArrayRef {
        Arc::new(Float64Array::from(values.to_vec()))
    }

    #[test]
    fn seconds_are_rounded_to_microseconds() {
        assert_eq!(micros(0.1), Some(100_000));
        assert_eq!(micros(-0.1), Some(-100_000));
        assert_eq!(micros(1.000_000_4), Some(1_000_000));
        assert_eq!(micros(0.999_999_9), Some(1_000_000));
        assert_eq!(micros(1_577_773_230.123), Some(1_577_773_230_123_000));
    }

    #[test]
    fn datetimes_far_away_are_exact() {
        // 9999-12-31 23:59:59, which stands for "never" in many files: its
        // microseconds are more than a double can tell apart.
        assert_eq!(micros(253_402_300_799.0), Some(253_402_300_799_000_000));
        assert_eq!(micros(-12_219_379_199.0), Some(-12_219_379_199_000_000));
    }

    #[test]
    fn numbers_of_seconds_that_do_not_fit_have_no_microseconds() {
        for seconds in [1e13, -1e13, 1e300, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(micros(seconds), None, "{seconds}");
        }
        assert_eq!(micros(f64::NAN), None);
    }

    #[test]
    fn times_that_arrow_does_not_have_are_null_and_counted() {
        let (column, lost) = times(
            &seconds(&[0.0, 86_399.5, 86_400.0, 91_800.0, -1.0]),
            TimeKind::Time,
        );
        let column = column.as_primitive::<Time64MicrosecondType>();
        let expected = [Some(0), Some(86_399_500_000), None, None, None];
        assert_eq!(column.iter().collect::<Vec<_>>(), expected);
        assert_eq!(lost, 3);

        let (column, lost) = times(&seconds(&[-1.0, 1e10, 2_147_483_647.0]), TimeKind::Date);
        let column = column.as_primitive::<Date32Type>();
        let expected = [Some(-1), None, Some(i32::MAX)];
        assert_eq!(column.iter().collect::<Vec<_>>(), expected);
        assert_eq!(lost, 1);
    }

    #[test]
    fn missing_times_are_not_counted() {
        let column: ArrayRef = Arc::new(Float64Array::from(vec![None, Some(1.0), Some(1e300)]));
        for kind in [TimeKind::DateTime, TimeKind::Duration, TimeKind::Time] {
            let (column, lost) = times(&column, kind);
            assert_eq!((column.null_count(), lost), (2, 1), "{kind:?}");
        }
    }

    #[test]
    fn cells_get_the_text_of_their_key() {
        let texts = StringViewArray::from(vec![Some("a"), Some("longer than 12 bytes"), None]);
        let keys = UInt32Array::from(vec![Some(1), None, Some(0), Some(2), Some(1)]);
        let column = plain_text(&DictionaryArray::new(keys, Arc::new(texts)));
        let long = Some("longer than 12 bytes");
        let expected = [long, None, Some("a"), None, long];
        assert_eq!(column.iter().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_column_without_any_text_is_null() {
        let texts = StringViewArray::from(Vec::<Option<&str>>::new());
        let keys = UInt32Array::from(vec![None, None]);
        let column = plain_text(&DictionaryArray::new(keys, Arc::new(texts)));
        assert_eq!(column.iter().collect::<Vec<_>>(), [None, None]);
    }

    /// The rows `rows` of numbers, text and times of day, of which some are null
    /// and those from row 87 on too late.
    fn batch_of(rows: Range<usize>) -> RecordBatch {
        // The text of a row has another key in other batches.
        let shift = rows.start % 4;
        let texts = [
            Some("short"),
            Some("longer than 12 bytes"),
            None,
            Some("also longer than that"),
        ];
        let texts: StringViewArray = (0..4).map(|key| texts[(key + shift) % 4]).collect();
        let keys: UInt32Array = rows
            .clone()
            .map(|row| (row % 5 != 0).then_some(((row + 4 - shift) % 4) as u32))
            .collect();
        let numbers: Int16Array = rows
            .clone()
            .map(|row| (row % 7 != 0).then_some((row % 1000) as i16))
            .collect();
        let times: Float64Array = rows.map(|row| Some(row as f64 * 1000.0)).collect();

        let columns: [(&str, ArrayRef); 3] = [
            ("number", Arc::new(numbers)),
            (
                "text",
                Arc::new(DictionaryArray::new(keys, Arc::new(texts))),
            ),
            ("time", Arc::new(times)),
        ];
        let fields = columns.iter().map(|(name, column)| {
            let mut field = Field::new(*name, column.data_type().clone(), true);
            if *name == "time" {
                let metadata = field.metadata_mut();
                metadata.insert("ferry.time".to_string(), "time".to_string());
            }
            field
        });
        let schema = Schema::new(fields.collect::<Vec<_>>());
        let columns = columns.into_iter().map(|(_, column)| column).collect();
        RecordBatch::try_new(Arc::new(schema), columns).unwrap()
    }

    /// `rows` rows read in batches of `size`, as batches of the stream, and how
    /// many times became null.
    fn converted(
        rows: usize,
        size: usize,
        row_count: Option<usize>,
        threads: usize,
    ) -> (Vec<RecordBatch>, usize) {
        let columns = ArrowColumns::new(&batch_of(0..0).schema(), None).unwrap();
        let batches = (0..rows)
            .step_by(size)
            .map(|start| Ok(batch_of(start..(start + size).min(rows))));
        let batches = columns.convert_all(batches, row_count, threads);
        let lost = columns.lost.iter().map(|n| n.load(Ordering::Relaxed)).sum();
        (batches.ok().unwrap(), lost)
    }

    #[test]
    fn small_batches_are_merged() {
        // A single one isn't.
        let whole = converted(95, 95, Some(95), 1);
        assert_eq!((whole.0.len(), whole.1), (1, 8));
        for threads in [1, 3, 100] {
            // How many rows there will be isn't always known.
            for row_count in [Some(95), Some(20), None] {
                for size in [1, 10, 94] {
                    let merged = converted(95, size, row_count, threads);
                    assert!(
                        merged == whole,
                        "{size} rows, {row_count:?}, {threads} threads"
                    );
                    for column in merged.0[0].columns() {
                        column.to_data().validate_full().unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn merged_batches_do_not_get_too_large() {
        let rows = 150_000;
        let size = SMALL_BATCH - 1;
        let (whole, _) = converted(rows, rows, Some(rows), 1);
        for (row_count, threads) in [(Some(rows), 8), (None, 3)] {
            let (merged, _) = converted(rows, size, row_count, threads);
            assert_eq!(merged.len(), 3);
            let mut start = 0;
            for batch in merged {
                assert!(batch.num_rows() <= MERGED_BATCH);
                assert!(batch == whole[0].slice(start, batch.num_rows()));
                start += batch.num_rows();
            }
            assert_eq!(start, rows);
        }
    }

    #[test]
    fn large_batches_are_not_merged() {
        let rows = 2 * SMALL_BATCH + 1;
        let (whole, _) = converted(rows, rows, Some(rows), 1);
        for threads in [1, 2] {
            let (batches, _) = converted(rows, SMALL_BATCH, Some(rows), threads);
            let sizes: Vec<usize> = batches.iter().map(RecordBatch::num_rows).collect();
            assert_eq!(sizes, [SMALL_BATCH, SMALL_BATCH, 1]);
            assert!(batches[1] == whole[0].slice(SMALL_BATCH, SMALL_BATCH));
        }
    }

    #[test]
    fn a_read_without_batches_or_columns_has_none() {
        assert!(converted(0, 1, Some(0), 2).0.is_empty());

        let schema = Arc::new(Schema::empty());
        let columns = ArrowColumns::new(&schema, None).unwrap();
        let options = RecordBatchOptions::new().with_row_count(Some(3));
        let batch = RecordBatch::try_new_with_options(schema, vec![], &options).unwrap();
        let batches = [Ok(batch.clone()), Ok(batch)].into_iter();
        let merged = columns.convert_all(batches, Some(6), 1).ok().unwrap();
        assert_eq!((merged.len(), merged[0].num_rows()), (1, 6));
    }

    #[test]
    fn a_read_that_fails_while_batches_are_merged_is_a_failure() {
        let columns = ArrowColumns::new(&batch_of(0..0).schema(), None).unwrap();
        for good in 0..5 {
            let batches = (0..good)
                .map(|i| Ok(batch_of(i..i + 1)))
                .chain([Err(Failure::Bug("stopped".to_string()))]);
            let failed = columns.convert_all(batches, Some(9), 2);
            assert!(matches!(failed, Err(Failure::Bug(text)) if text == "stopped"));
        }
    }

    #[test]
    fn a_name_that_c_can_not_hold_is_a_failure() {
        let schema = Schema::new(vec![Field::new("a\0b", DataType::Float64, true)]);
        assert!(ArrowColumns::new(&schema, None).is_err());
        assert!(ArrowColumns::new(&schema, Some(&["a".to_string()])).is_ok());
        assert!(ArrowColumns::new(&schema, Some(&[])).is_err());
    }

    #[test]
    fn addresses_are_decimal_numbers() {
        assert_eq!(parse_address("4096").ok(), Some(4096));
        for wrong in ["", "0", "0x10", "-1"] {
            assert!(parse_address(wrong).is_err(), "{wrong:?}");
        }
    }
}
