//! The data of a read as R vectors, one per column.
//!
//! R can only be called from the main thread. So that thread allocates the
//! vectors, hands each batch to a worker thread with the parts of them its
//! rows go to, and creates the R strings: the workers write the numbers. Text
//! comes as a dictionary, so that each string is only created once per batch,
//! and those of the batches before are looked up, which is faster than to have
//! R find them.

use std::cell::Cell;
use std::mem::MaybeUninit;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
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
use savvy::{
    NotAvailableValue, OwnedIntegerSexp, OwnedListSexp, OwnedRealSexp, OwnedStringSexp, Sexp,
};
use savvy_ffi::{
    INTEGER, R_CHAR, R_NaString, R_NilValue, REAL, Rf_mkCharLenCE, SET_STRING_ELT, SEXP,
};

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

/// Whether `field` is of text, all of which are dictionaries.
fn is_text(field: &Field) -> bool {
    matches!(field.data_type(), DataType::Dictionary(_, _))
}

/// Have R make room for vectors of `fields`, of `rows` rows, at once. It
/// would otherwise do so little by little as they are allocated, and run the
/// garbage collector each time.
fn grow_heap(fields: &Fields, rows: usize) -> savvy::Result<()> {
    /// The most bytes this was done for: R keeps most of the room it made. It
    /// has 64 MB when it starts.
    static GROWN: AtomicUsize = AtomicUsize::new(64 << 20);

    let row_len: usize = fields.iter().map(|field| cell_len(field)).sum();
    let bytes = rows.saturating_mul(row_len);
    if bytes > GROWN.fetch_max(bytes, Ordering::Relaxed) {
        // Never written to, it takes no memory itself. If there isn't enough
        // for it, there isn't for the vectors either.
        //
        // SAFETY: nothing reads it.
        drop(unsafe { OwnedRealSexp::new_without_init(bytes.div_ceil(size_of::<f64>()))? });
    }
    Ok(())
}

/// The bytes that a value of `field` takes in its vector.
fn cell_len(field: &Field) -> usize {
    match field.data_type() {
        DataType::Int8 | DataType::Int16 | DataType::Int32 => size_of::<i32>(),
        // As long as a pointer to a string.
        _ => size_of::<f64>(),
    }
}

/// A vector per field, of `rows` rows.
fn new_vectors(fields: &Fields, rows: usize) -> savvy::Result<Vec<Vector>> {
    grow_heap(fields, rows)?;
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
            texts.push(TextVector {
                vector: x,
                known: KnownStrings::default(),
            });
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
    let mut texts = Vec::new();
    for (column, slot) in batch.columns().iter().zip(slots) {
        match slot {
            Slot::Integer(out) => write_integers(column, out, na.integer)?,
            Slot::Real(out) => write_reals(column, out, na.real)?,
            Slot::Text => match column.as_dictionary_opt() {
                Some(column) => texts.push(EncodedText::new(column)),
                None => return Err(unexpected_type(column.data_type())),
            },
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

/// A text column of a batch, whose rows are numbers of its distinct values.
struct EncodedText {
    values: StringViewArray,
    /// For each row, 0 if it is missing, or the 1-based position in `values`
    /// of its value.
    codes: Vec<u32>,
    /// The hashes of `values`. None if most rows have a text of their own, as
    /// those of later batches will have others then.
    hashes: Vec<u64>,
}

impl EncodedText {
    fn new(column: &DictionaryArray<UInt32Type>) -> Self {
        let keys = column.keys();
        let codes: Vec<u32> = match keys.nulls() {
            None => keys.values().iter().map(|key| key + 1).collect(),
            Some(nulls) => {
                let keys = keys.values().iter().zip(nulls);
                keys.map(|(key, valid)| if valid { key + 1 } else { 0 })
                    .collect()
            }
        };
        let values = column.values().as_string_view().clone();
        let hashes = if values.len() <= codes.len() / 2 {
            // The same for every batch.
            let hasher = RandomState::with_seeds(1, 2, 3, 4);
            let hashes = (0..values.len()).map(|i| hasher.hash_one(values.value(i)));
            hashes.collect()
        } else {
            Vec::new()
        };
        Self {
            values,
            codes,
            hashes,
        }
    }
}

/// The vector of a text column, and the strings it has so far.
struct TextVector<'a> {
    vector: &'a mut OwnedStringSexp,
    known: KnownStrings,
}

/// The R strings of a text column, to look up instead of creating them again.
/// They are in its vector, which protects them from the garbage collector.
#[derive(Default)]
struct KnownStrings {
    strings: HashTable<KnownString>,
    /// Whether later batches had mostly other text, so that it isn't worth it.
    given_up: bool,
}

struct KnownString {
    hash: u64,
    string: SEXP,
    /// Its bytes, which stay where they are as long as the string.
    start: *const u8,
    len: usize,
}

impl KnownStrings {
    /// The string of each value of `text`, null if it isn't known.
    fn find(&mut self, text: &EncodedText) -> Vec<Cell<SEXP>> {
        let n = text.values.len();
        if self.strings.is_empty() || text.hashes.is_empty() {
            return vec![Cell::new(std::ptr::null_mut()); n];
        }
        let mut found = 0;
        let strings = text.hashes.iter().enumerate().map(|(i, &hash)| {
            let value = text.values.value(i).as_bytes();
            let known = self.strings.find(hash, |known| {
                // SAFETY: the string is protected, and has so many bytes.
                known.hash == hash
                    && value == unsafe { std::slice::from_raw_parts(known.start, known.len) }
            });
            Cell::new(known.map_or(std::ptr::null_mut(), |known| {
                found += 1;
                known.string
            }))
        });
        let strings = strings.collect();
        if found < n / 2 {
            *self = Self {
                strings: HashTable::new(),
                given_up: true,
            };
        }
        strings
    }

    /// Add the `strings` of the values of `text` that `find()` didn't know,
    /// which are in the column's vector by now. Those that are null aren't used
    /// by any row.
    fn add(&mut self, text: &EncodedText, unknown: &[usize], strings: &[Cell<SEXP>]) {
        if self.given_up || text.hashes.is_empty() {
            return;
        }
        for &i in unknown {
            let (hash, string) = (text.hashes[i], strings[i].get());
            if string.is_null() {
                continue;
            }
            let known = KnownString {
                hash,
                string,
                // SAFETY: it is a string.
                start: unsafe { R_CHAR(string) }.cast(),
                len: text.values.value(i).len(),
            };
            self.strings.insert_unique(hash, known, |known| known.hash);
        }
    }
}

/// Write the text columns of a batch, whose first row is `first_row`, into
/// `vectors`.
fn write_text(
    vectors: &mut [TextVector],
    first_row: usize,
    texts: &[EncodedText],
) -> Result<(), Failure> {
    /// A text column to write.
    struct Column<'a> {
        vector: SEXP,
        codes: &'a [u32],
        /// Its distinct values: where the bytes of each start, and how many.
        values: Vec<(*const u8, i32)>,
        /// The R string of each value, null until it is known.
        strings: Vec<Cell<SEXP>>,
        /// The values whose string wasn't known before.
        unknown: Vec<usize>,
    }

    let mut columns = Vec::with_capacity(texts.len());
    for (to, text) in vectors.iter_mut().zip(texts) {
        if first_row + text.codes.len() > to.vector.len() {
            return Err(Failure::Bug("a text column is too long".to_string()));
        }
        let values = (0..text.values.len()).map(|i| {
            // The one of rows without text is empty.
            let value = text.values.value(i);
            let len = i32::try_from(value.len()).map_err(|_| Failure::TextTooLong)?;
            Ok((value.as_ptr(), len))
        });
        let values = values.collect::<Result<_, Failure>>()?;
        let strings = to.known.find(text);
        let unknown = strings.iter().enumerate();
        let unknown = unknown.filter_map(|(i, string)| string.get().is_null().then_some(i));
        columns.push(Column {
            vector: to.vector.inner(),
            codes: &text.codes,
            values,
            unknown: unknown.collect(),
            strings,
        });
    }

    let to_write = columns.as_slice();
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
            for column in to_write {
                let values = column.values.as_ptr();
                let strings = column.strings.as_ptr();
                for (i, &code) in column.codes.iter().enumerate() {
                    let string = if code == 0 {
                        R_NaString
                    } else {
                        let value = code as usize - 1;
                        let known = &*strings.add(value);
                        let mut string = known.get();
                        if string.is_null() {
                            let (start, len) = values.add(value).read();
                            string = Rf_mkCharLenCE(start.cast(), len, savvy_ffi::cetype_t_CE_UTF8);
                            known.set(string);
                        }
                        string
                    };
                    SET_STRING_ELT(column.vector, (first_row + i) as isize, string);
                }
            }
            R_NilValue
        })?;
    }
    for ((to, text), column) in vectors.iter_mut().zip(texts).zip(&columns) {
        to.known.add(text, &column.unknown, &column.strings);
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

    #[test]
    fn the_codes_of_rows_are_those_of_their_values() {
        let keys = vec![Some(1), None, Some(0), Some(1)].into();
        let values = StringViewArray::from_iter_values(["a", "b"]);
        let column = DictionaryArray::new(keys, std::sync::Arc::new(values));
        assert_eq!(EncodedText::new(&column).codes, [2, 0, 1, 2]);
    }

    #[test]
    fn only_text_that_rows_repeat_is_hashed() {
        let hashes = |keys: Vec<u32>| {
            let values = StringViewArray::from_iter_values(["a", "b"]);
            let column = DictionaryArray::new(keys.into(), std::sync::Arc::new(values));
            EncodedText::new(&column).hashes
        };
        assert_eq!(hashes(vec![0, 1, 1]), []);
        let repeated = hashes(vec![0, 1, 1, 0]);
        assert_eq!(repeated.len(), 2);
        assert_eq!(hashes(vec![1, 0, 1, 0, 1]), repeated);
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
