//! The data of a read as R vectors, one per column.
//!
//! R can only be called from the main thread. So that thread allocates the
//! vectors, hands each batch to a worker thread with the parts of them its
//! rows go to, and creates the R strings: the workers write the numbers, and
//! find the distinct values of text, so that each is only created once per
//! batch.

use std::mem::MaybeUninit;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::channel;

use ahash::RandomState;
use arrow_array::cast::AsArray;
use arrow_array::types::{
    ArrowPrimitiveType, Float32Type, Float64Type, Int8Type, Int16Type, Int32Type, Int64Type,
    UInt32Type,
};
use arrow_array::{Array, ArrayRef, DictionaryArray, RecordBatch, StringViewArray};
use arrow_schema::{DataType, Field, Fields};
use ferry_core::{Batches, ReadError, TimeKind, label_of_field};
use hashbrown::HashTable;
use hashbrown::hash_table::Entry;
use savvy::{
    NotAvailableValue, OwnedIntegerSexp, OwnedListSexp, OwnedRealSexp, OwnedStringSexp, Sexp,
};
use savvy_ffi::{INTEGER, R_NaString, R_NilValue, REAL, Rf_mkCharLenCE, SET_STRING_ELT, SEXP};

use crate::error::Failure;
use crate::interrupts::Interrupts;

/// Reads with fewer rows than this aren't worth handing to other threads.
const MIN_PARALLEL_ROWS: usize = 1000;

/// The rows of `batches` as a list of `columns`, a named list with a vector
/// each, and `n_rows`. Up to `threads` batches are converted at a time. Errors
/// after one of `interrupts`.
pub fn read_columns(
    batches: Batches,
    threads: usize,
    interrupts: &Interrupts,
) -> Result<Sexp, Failure> {
    let schema = batches.schema();
    let row_count = batches.row_count();
    let batches = batches.map(|batch| {
        interrupts.check()?;
        batch
    });
    let (rows, batches): (usize, BatchIter) = match row_count {
        Some(rows) => (rows, Box::new(batches)),
        None => {
            let batches: Vec<RecordBatch> = batches.collect::<Result<_, _>>()?;
            let rows = batches.iter().map(RecordBatch::num_rows).sum();
            (rows, Box::new(batches.into_iter().map(Ok)))
        }
    };
    let n_rows = i32::try_from(rows).map_err(|_| Failure::TooManyRows(rows))?;

    let mut vectors = new_vectors(schema.fields(), rows)?;
    let threads = if rows < MIN_PARALLEL_ROWS { 1 } else { threads };
    fill(&mut vectors, batches, rows, threads)?;

    let mut columns = OwnedListSexp::new(vectors.len(), true)?;
    for (i, (field, vector)) in schema.fields().iter().zip(vectors).enumerate() {
        columns.set_name_and_value(i, field.name(), vector.finish(field)?)?;
    }
    let mut out = OwnedListSexp::new(2, true)?;
    out.set_name_and_value(0, "columns", columns)?;
    out.set_name_and_value(1, "n_rows", OwnedIntegerSexp::try_from_scalar(n_rows)?)?;
    Ok(out.into())
}

/// Whether `field` is of text: labels are dictionaries of it.
fn is_text(field: &Field) -> bool {
    matches!(
        field.data_type(),
        DataType::Utf8View | DataType::Dictionary(_, _)
    )
}

/// A vector per field, of `rows` rows.
fn new_vectors(fields: &Fields, rows: usize) -> savvy::Result<Vec<Vector>> {
    // Text last: allocating runs the garbage collector, which goes through
    // every element of the character vectors there are.
    let mut order: Vec<usize> = (0..fields.len()).collect();
    order.sort_by_key(|&i| is_text(&fields[i]));
    let mut vectors: Vec<Option<Vector>> = fields.iter().map(|_| None).collect();
    for i in order {
        vectors[i] = Some(Vector::new(&fields[i], rows)?);
    }
    Ok(vectors.into_iter().flatten().collect())
}

type BatchIter<'a> = Box<dyn Iterator<Item = Result<RecordBatch, ReadError>> + 'a>;

/// A column's vector.
enum Vector {
    Integer(OwnedIntegerSexp),
    Real(OwnedRealSexp),
    Text(OwnedStringSexp),
}

impl Vector {
    /// The vector of `field` for `rows` rows, which hold nothing yet: `fill()`
    /// has to write them all before it is used.
    fn new(field: &Field, rows: usize) -> savvy::Result<Self> {
        Ok(match field.data_type() {
            _ if is_text(field) => Self::Text(OwnedStringSexp::new(rows)?),
            // SAFETY: if `fill()` doesn't write all rows, it fails, and
            // `read_columns()` drops the vectors.
            DataType::Int8 | DataType::Int16 | DataType::Int32 => {
                Self::Integer(unsafe { OwnedIntegerSexp::new_without_init(rows)? })
            }
            // SAFETY: as above.
            _ => Self::Real(unsafe { OwnedRealSexp::new_without_init(rows)? }),
        })
    }

    /// Where its values go, or none if it is text, which the main thread writes.
    fn slot(&mut self) -> Slot<'_> {
        /// The `len` elements from `start`.
        ///
        /// # Safety
        ///
        /// They have to be a vector's that is borrowed as long as the slice.
        unsafe fn slice<'a, T>(start: *mut T, len: usize) -> &'a mut [MaybeUninit<T>] {
            if len == 0 {
                // R's empty vectors have no valid address.
                return &mut [];
            }
            unsafe { std::slice::from_raw_parts_mut(start.cast(), len) }
        }
        // SAFETY: the vector has `len()` elements, and the slot borrows it.
        match self {
            Self::Integer(x) => Slot::Integer(unsafe { slice(INTEGER(x.inner()), x.len()) }),
            Self::Real(x) => Slot::Real(unsafe { slice(REAL(x.inner()), x.len()) }),
            Self::Text(_) => Slot::Text,
        }
    }

    fn inner(&self) -> SEXP {
        match self {
            Self::Integer(x) => x.inner(),
            Self::Real(x) => x.inner(),
            Self::Text(x) => x.inner(),
        }
    }

    /// The vector with the class of what `field` holds, and the label of its
    /// variable.
    fn finish(self, field: &Field) -> savvy::Result<Sexp> {
        // `self` protects it from the garbage collector.
        let mut x = Sexp(self.inner());
        if let Some(label) = label_of_field(field) {
            set_text(&mut x, "label", label)?;
        }
        match TimeKind::of_field(field) {
            Some(TimeKind::Date) => x.set_class(["Date"])?,
            // In UTC, like haven's, R shows the clock time that is stored
            // whatever its own time zone is.
            Some(TimeKind::DateTime) => {
                set_text(&mut x, "tzone", "UTC")?;
                x.set_class(["POSIXct", "POSIXt"])?;
            }
            Some(TimeKind::Time) => {
                set_text(&mut x, "units", "secs")?;
                x.set_class(["hms", "difftime"])?;
            }
            Some(TimeKind::Duration) => {
                set_text(&mut x, "units", "secs")?;
                x.set_class(["difftime"])?;
            }
            None => {}
        }
        match self {
            Self::Integer(x) => x.into(),
            Self::Real(x) => x.into(),
            Self::Text(x) => x.into(),
        }
    }
}

/// Give `x` the attribute `name` of the text `value`.
fn set_text(x: &mut Sexp, name: &str, value: &str) -> savvy::Result<()> {
    let value = OwnedStringSexp::try_from_scalar(value)?;
    // Not `value.into()`, which would no longer protect it from the garbage
    // collector, as setting an attribute can run it.
    x.set_attrib(name, Sexp(value.inner()))
}

/// Write the rows of `batches` into `vectors`, which have room for `rows`: it is
/// an error if there are more or fewer.
fn fill(
    vectors: &mut [Vector],
    batches: BatchIter,
    rows: usize,
    threads: usize,
) -> Result<(), Failure> {
    let mut unfilled = Vec::with_capacity(vectors.len());
    let mut texts = Vec::new();
    for vector in vectors {
        if let Vector::Text(x) = vector {
            texts.push(x);
            unfilled.push(Slot::Text);
        } else {
            unfilled.push(vector.slot());
        }
    }
    let na = Missing {
        integer: i32::na(),
        real: f64::na(),
    };

    let mut filled = 0;
    // The scope waits for its threads however it is left, so none writes to a
    // vector that is gone.
    rayon::in_place_scope(|scope| {
        let (sender, receiver) = channel::<Converted>();
        let mut running = 0;
        for batch in batches {
            let batch = batch?;
            let first_row = filled;
            filled += batch.num_rows();
            if filled > rows {
                return Err(wrong_row_count(rows));
            }
            let slots: Vec<Slot> = unfilled
                .iter_mut()
                .map(|slot| slot.split_off_first(batch.num_rows()))
                .collect();
            if threads <= 1 {
                let converted = convert(batch, slots, na).map_err(Failure::Bug)?;
                write_text(&mut texts, first_row, &converted)?;
                continue;
            }
            // Those that are done, and one more if there are too many.
            while let Some((first_row, converted)) = if running < threads {
                receiver.try_recv().ok()
            } else {
                receiver.recv().ok()
            } {
                running -= 1;
                write_text(&mut texts, first_row, &converted.map_err(Failure::Bug)?)?;
            }
            running += 1;
            let sender = sender.clone();
            scope.spawn(move |_| {
                let converted = catch_unwind(AssertUnwindSafe(|| convert(batch, slots, na)))
                    .unwrap_or_else(|_| Err("a thread panicked".to_string()));
                // Nobody receives it if the read has failed.
                let _ = sender.send((first_row, converted));
            });
        }
        drop(sender);
        for (first_row, converted) in receiver {
            write_text(&mut texts, first_row, &converted.map_err(Failure::Bug)?)?;
        }
        Ok(())
    })?;
    if filled < rows {
        return Err(wrong_row_count(rows));
    }
    Ok(())
}

/// The parsers check it, so that this is a bug.
fn wrong_row_count(expected: usize) -> Failure {
    Failure::Bug(format!("the parser didn't return {expected} rows"))
}

/// The first row of a batch, and its text columns, or what went wrong.
type Converted = (usize, Result<Vec<EncodedText>, String>);

/// R's missing values, which only its main thread should ask for.
#[derive(Clone, Copy)]
struct Missing {
    integer: i32,
    real: f64,
}

/// Where the values of a column go, which holds nothing yet.
enum Slot<'a> {
    Integer(&'a mut [MaybeUninit<i32>]),
    Real(&'a mut [MaybeUninit<f64>]),
    /// Text is written by the main thread.
    Text,
}

impl Slot<'_> {
    /// Its first `rows` elements, leaving the others.
    fn split_off_first(&mut self, rows: usize) -> Self {
        fn split<'a, T>(slice: &mut &'a mut [T], rows: usize) -> &'a mut [T] {
            let (first, rest) = std::mem::take(slice).split_at_mut(rows);
            *slice = rest;
            first
        }
        match self {
            Self::Integer(slice) => Self::Integer(split(slice, rows)),
            Self::Real(slice) => Self::Real(split(slice, rows)),
            Self::Text => Self::Text,
        }
    }
}

/// Write the numbers of `batch` into `slots`, a slot per column, and return its
/// text columns.
fn convert(batch: RecordBatch, slots: Vec<Slot>, na: Missing) -> Result<Vec<EncodedText>, String> {
    let mut encoder = TextEncoder::default();
    let mut texts = Vec::new();
    for (column, slot) in batch.columns().iter().zip(slots) {
        match slot {
            Slot::Integer(out) => write_integers(column, out, na.integer)?,
            Slot::Real(out) => write_reals(column, out, na.real)?,
            Slot::Text => texts.push(match column.as_dictionary_opt() {
                Some(column) => EncodedText::from_dictionary(column),
                None => encoder.encode(column.as_string_view().clone()),
            }),
        }
    }
    Ok(texts)
}

fn write_integers(column: &ArrayRef, out: &mut [MaybeUninit<i32>], na: i32) -> Result<(), String> {
    match column.data_type() {
        DataType::Int8 => write::<Int8Type, _>(column, out, na, i32::from),
        DataType::Int16 => write::<Int16Type, _>(column, out, na, i32::from),
        DataType::Int32 => write::<Int32Type, _>(column, out, na, |v| v),
        other => return Err(unexpected_type(other)),
    }
    Ok(())
}

fn write_reals(column: &ArrayRef, out: &mut [MaybeUninit<f64>], na: f64) -> Result<(), String> {
    match column.data_type() {
        DataType::Int64 => write::<Int64Type, _>(column, out, na, |v| v as f64),
        DataType::Float32 => write::<Float32Type, _>(column, out, na, f64::from),
        DataType::Float64 => write::<Float64Type, _>(column, out, na, |v| v),
        other => return Err(unexpected_type(other)),
    }
    Ok(())
}

fn unexpected_type(data_type: &DataType) -> String {
    format!("a column has the unexpected type {data_type}")
}

/// Write `column`, an array of `T`, into `out`, which is as long.
fn write<T: ArrowPrimitiveType, R: Copy>(
    column: &ArrayRef,
    out: &mut [MaybeUninit<R>],
    na: R,
    convert: impl Fn(T::Native) -> R,
) {
    let column = column.as_primitive::<T>();
    for (out, &value) in out.iter_mut().zip(column.values()) {
        out.write(convert(value));
    }
    if let Some(nulls) = column.nulls().filter(|nulls| nulls.null_count() > 0) {
        for (out, valid) in out.iter_mut().zip(nulls) {
            if !valid {
                out.write(na);
            }
        }
    }
}

/// A text column of a batch, whose rows are numbers of distinct values.
struct EncodedText {
    values: StringViewArray,
    /// Where in `values` each distinct value is.
    distinct: Vec<u32>,
    /// For each row, 0 if it is missing, or the 1-based position in
    /// `distinct` of its value.
    codes: Vec<u32>,
}

impl EncodedText {
    /// `column`, whose values the parser has numbered.
    fn from_dictionary(column: &DictionaryArray<UInt32Type>) -> Self {
        let values = column.values().as_string_view().clone();
        let keys = column.keys();
        let codes = match keys.nulls() {
            None => keys.values().iter().map(|key| key + 1).collect(),
            Some(nulls) => {
                let keys = keys.values().iter().zip(nulls);
                keys.map(|(key, valid)| if valid { key + 1 } else { 0 })
                    .collect()
            }
        };
        Self {
            distinct: (0..values.len() as u32).collect(),
            values,
            codes,
        }
    }
}

/// Finds the distinct values of text columns.
#[derive(Default)]
struct TextEncoder {
    /// The codes of the values found, reused between columns.
    table: HashTable<u32>,
    hasher: RandomState,
}

impl TextEncoder {
    fn encode(&mut self, values: StringViewArray) -> EncodedText {
        let Self { table, hasher } = self;
        table.clear();
        let mut distinct: Vec<u32> = Vec::new();
        let mut codes = Vec::with_capacity(values.len());
        for row in 0..values.len() {
            if values.is_null(row) {
                codes.push(0);
                continue;
            }
            let value = values.value(row);
            let known = |code: u32| values.value(distinct[code as usize - 1] as usize);
            let entry = table.entry(
                hasher.hash_one(value),
                |&code| known(code) == value,
                |&code| hasher.hash_one(known(code)),
            );
            codes.push(match entry {
                Entry::Occupied(entry) => *entry.get(),
                Entry::Vacant(entry) => {
                    let code = distinct.len() as u32 + 1;
                    entry.insert(code);
                    distinct.push(row as u32);
                    code
                }
            });
        }
        EncodedText {
            values,
            distinct,
            codes,
        }
    }
}

/// Write the text columns of a batch, whose first row is `first_row`, into
/// `vectors`.
fn write_text(
    vectors: &mut [&mut OwnedStringSexp],
    first_row: usize,
    texts: &[EncodedText],
) -> Result<(), Failure> {
    /// A text column to write.
    struct Column<'a> {
        vector: SEXP,
        /// Its distinct values, as a part of `distinct`.
        distinct: Range<usize>,
        codes: &'a [u32],
    }

    let mut distinct = Vec::new();
    let mut columns = Vec::with_capacity(texts.len());
    let mut most_distinct = 0;
    for (vector, text) in vectors.iter().zip(texts) {
        if first_row + text.codes.len() > vector.len() {
            return Err(Failure::Bug("a text column is too long".to_string()));
        }
        let start = distinct.len();
        for &i in &text.distinct {
            let value = text.values.value(i as usize);
            let len = i32::try_from(value.len()).map_err(|_| Failure::TextTooLong)?;
            distinct.push((value.as_ptr(), len));
        }
        most_distinct = most_distinct.max(text.distinct.len());
        columns.push(Column {
            vector: vector.inner(),
            distinct: start..distinct.len(),
            codes: &text.codes,
        });
    }

    // The R string of each code of a column, null until it is created.
    let mut strings: Vec<SEXP> = vec![std::ptr::null_mut(); most_distinct + 1];
    let strings = strings.as_mut_ptr();
    let (columns, distinct) = (columns.as_slice(), distinct.as_slice());
    // SAFETY: This is R's main thread. An R error jumps out of the closure,
    // which owns nothing. Rows are within their vectors, as checked above, and
    // codes at most the number of distinct values. Nothing else protects a new
    // string from the garbage collector, so each is put into its vector before
    // the next is created.
    //
    // All columns are written in one `unwind_protect()`, as each allocates
    // memory of R's: with one per column, files with thousands of them would
    // have the garbage collector run most of the time.
    unsafe {
        savvy::unwind_protect(|| {
            strings.write(R_NaString);
            for column in columns {
                let distinct = distinct.as_ptr().add(column.distinct.start);
                strings.add(1).write_bytes(0, column.distinct.len());
                for (i, &code) in column.codes.iter().enumerate() {
                    let code = code as usize;
                    let mut string = strings.add(code).read();
                    if string.is_null() {
                        let (start, len) = distinct.add(code - 1).read();
                        string = Rf_mkCharLenCE(start.cast(), len, savvy_ffi::cetype_t_CE_UTF8);
                        strings.add(code).write(string);
                    }
                    SET_STRING_ELT(column.vector, (first_row + i) as isize, string);
                }
            }
            R_NilValue
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The values of `slot`, all of which have one.
    fn values(slot: &[MaybeUninit<i32>]) -> Vec<i32> {
        slot.iter().map(|x| unsafe { x.assume_init() }).collect()
    }

    /// What the codes of `text` stand for.
    fn decoded(text: &EncodedText) -> Vec<Option<&str>> {
        text.codes
            .iter()
            .map(|&code| {
                let first = text.distinct[(code as usize).checked_sub(1)?];
                Some(text.values.value(first as usize))
            })
            .collect()
    }

    #[test]
    fn codes_stand_for_the_values_of_their_rows() {
        let long = "longer than what a view holds itself";
        let values = [Some("b"), None, Some(""), Some(long), Some("b"), Some(long)];
        let text = TextEncoder::default().encode(StringViewArray::from_iter(values));
        assert_eq!(decoded(&text), values);
        assert_eq!(text.distinct, [0, 2, 3]);
    }

    #[test]
    fn an_encoder_forgets_the_values_of_the_column_before() {
        let mut encoder = TextEncoder::default();
        encoder.encode(StringViewArray::from_iter_values(["a", "b", "c"]));
        let text = encoder.encode(StringViewArray::from_iter_values(["c", "a", "c"]));
        assert_eq!(decoded(&text), [Some("c"), Some("a"), Some("c")]);
    }

    #[test]
    fn many_distinct_values_keep_their_codes() {
        let values: Vec<String> = (0..10_000).map(|i| (i % 3000).to_string()).collect();
        let text = TextEncoder::default().encode(StringViewArray::from_iter_values(&values));
        assert_eq!(text.distinct.len(), 3000);
        let expected: Vec<_> = values.iter().map(|v| Some(v.as_str())).collect();
        assert_eq!(decoded(&text), expected);
    }

    #[test]
    fn dictionaries_keep_their_numbers() {
        let keys = vec![Some(1), None, Some(0), Some(1)].into();
        let values = StringViewArray::from_iter_values(["a", "b"]);
        let column = DictionaryArray::new(keys, std::sync::Arc::new(values));
        let text = EncodedText::from_dictionary(&column);
        assert_eq!(decoded(&text), [Some("b"), None, Some("a"), Some("b")]);
    }

    #[test]
    fn missing_numbers_are_rs() {
        let column: ArrayRef =
            std::sync::Arc::new(arrow_array::Int8Array::from(vec![Some(-3), None, Some(7)]));
        let mut out = [MaybeUninit::new(0); 3];
        write_integers(&column, &mut out, i32::MIN).unwrap();
        assert_eq!(values(&out), [-3, i32::MIN, 7]);
    }

    #[test]
    fn slots_are_split_in_order() {
        let mut numbers = [1, 2, 3, 4, 5].map(MaybeUninit::new);
        let mut slot = Slot::Integer(&mut numbers);
        for expected in [&[1, 2][..], &[], &[3, 4, 5]] {
            let Slot::Integer(first) = slot.split_off_first(expected.len()) else {
                panic!("not integers");
            };
            assert_eq!(values(first), expected);
        }
    }
}
