//! What a read returns, and how its columns are decoded.
//!
//! A format describes the columns of a read once, as [`OutputColumn`]s: each
//! has a name, an Arrow type and a way to decode its cells from the rows'
//! bytes. A [`RowDecoder`] holds them, and both the schema of the read and
//! its batches come from it, so the two can't disagree.

use crate::diagnostics::{Diagnostics, TextTally};
use crate::text_utils::{decode_field_into, up_to_nul};
use crate::times::TimeKind;
use crate::variables::label_field;
use crate::ScanOptions;
use arrow_array::builder::{PrimitiveBuilder, StringViewBuilder};
use arrow_array::types::{ArrowPrimitiveType, Float64Type};
use arrow_array::{ArrayRef, RecordBatch, RecordBatchOptions};
use arrow_schema::{ArrowError, DataType, Field, Schema, SchemaRef};
use encoding_rs::Encoding;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::ops::Range;
use std::sync::Arc;

/// Why a file couldn't be read.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("{0}")]
    Message(String),
    #[error("not found: {0}")]
    ColumnNotFound(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Sas(#[from] crate::sas::Error),
    #[error(transparent)]
    Stata(#[from] crate::stata::Error),
    #[error(transparent)]
    Spss(#[from] crate::spss::Error),
}

impl From<ArrowError> for ReadError {
    fn from(e: ArrowError) -> Self {
        Self::Message(e.to_string())
    }
}

pub type ReadResult<T> = std::result::Result<T, ReadError>;

pub(crate) type BatchIter = Box<dyn Iterator<Item = ReadResult<RecordBatch>> + Send>;

/// The rows of a read, in file order, decoded as they are asked for.
pub struct Batches {
    schema: SchemaRef,
    row_count: Option<usize>,
    iter: BatchIter,
}

impl Batches {
    /// `row_count` is what [`Self::row_count`] returns.
    pub(crate) fn new(
        schema: SchemaRef,
        row_count: Option<usize>,
        iter: impl Iterator<Item = ReadResult<RecordBatch>> + Send + 'static,
    ) -> Self {
        Self {
            schema,
            row_count,
            iter: Box::new(iter),
        }
    }

    /// No rows.
    pub(crate) fn empty(schema: SchemaRef) -> Self {
        Self::new(schema, Some(0), std::iter::empty())
    }

    /// The schema of every batch, known before any data is read.
    pub fn schema(&self) -> SchemaRef {
        Arc::clone(&self.schema)
    }

    /// The rows of all batches, which memory can be allocated for, as the
    /// file is large enough to hold them. `None` if the file records more rows
    /// than it seems to have, so that it is probably damaged.
    pub fn row_count(&self) -> Option<usize> {
        self.row_count
    }
}

impl Iterator for Batches {
    type Item = ReadResult<RecordBatch>;

    fn next(&mut self) -> Option<Self::Item> {
        self.iter.next()
    }
}

/// Decodes one column of a batch.
pub(crate) trait ColumnDecoder {
    /// Decode the column's cell of each of `rows`, `row_len` bytes each.
    fn push(&mut self, rows: &[u8], row_len: usize);

    fn finish(self: Box<Self>) -> ArrayRef;
}

/// Where the decoders of a batch record their warnings, for columns that don't
/// have a place of their own: see [`OutputColumn::reporting_text`].
pub(crate) type BatchDiagnostics<'a> = Option<&'a Arc<Diagnostics>>;

type NewDecoder = dyn Fn(usize, BatchDiagnostics) -> Box<dyn ColumnDecoder> + Send + Sync;

/// A column of a read: `new_decoder` makes the decoder of a batch, given the
/// rows it will hold.
pub(crate) struct OutputColumn {
    field: Field,
    new_decoder: Box<NewDecoder>,
}

impl OutputColumn {
    /// A column of `T`, whose cells are the `field` bytes of each row. A row
    /// too short to have them is null.
    pub(crate) fn values<T: ArrowPrimitiveType>(
        name: impl Into<String>,
        field: Range<usize>,
        read: impl Fn(&[u8]) -> Option<T::Native> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self {
            field: Field::new(name, T::DATA_TYPE, true),
            new_decoder: Box::new(move |rows, _| {
                Box::new(Values::<T, _> {
                    field: field.clone(),
                    read: read.clone(),
                    builder: PrimitiveBuilder::with_capacity(rows),
                })
            }),
        }
    }

    /// [`Self::values`] of times, which `read` returns as `kind` says.
    pub(crate) fn times(
        name: impl Into<String>,
        field: Range<usize>,
        kind: TimeKind,
        read: impl Fn(&[u8]) -> Option<f64> + Clone + Send + Sync + 'static,
    ) -> Self {
        let mut column = Self::values::<Float64Type>(name, field, read);
        column.field = kind.mark(column.field);
        column
    }

    /// The column, of a variable with this `label`.
    pub(crate) fn with_label(self, label: Option<&str>) -> Self {
        Self {
            field: label_field(self.field, label),
            ..self
        }
    }

    /// A text column: `new_writer` makes the closure that appends each cell of
    /// a batch, the `field` bytes of a row, to the column. The closure is per
    /// batch, so it can hold buffers. A row too short for the cell is null.
    pub(crate) fn text<W>(
        name: impl Into<String>,
        field: Range<usize>,
        new_writer: impl Fn() -> W + Send + Sync + 'static,
    ) -> Self
    where
        W: FnMut(&[u8], &mut StringViewBuilder) + 'static,
    {
        Self::reporting_text(name, field, move |_| new_writer())
    }

    /// [`Self::text`] whose warnings go where the batch's do.
    pub(crate) fn reporting_text<W>(
        name: impl Into<String>,
        field: Range<usize>,
        new_writer: impl Fn(BatchDiagnostics) -> W + Send + Sync + 'static,
    ) -> Self
    where
        W: FnMut(&[u8], &mut StringViewBuilder) + 'static,
    {
        Self {
            field: Field::new(name, DataType::Utf8View, true),
            new_decoder: Box::new(move |rows, diagnostics| {
                Box::new(Text {
                    field: field.clone(),
                    write: new_writer(diagnostics),
                    builder: StringViewBuilder::with_capacity(rows),
                })
            }),
        }
    }
}

struct Values<T: ArrowPrimitiveType, F> {
    field: Range<usize>,
    read: F,
    builder: PrimitiveBuilder<T>,
}

impl<T, F> ColumnDecoder for Values<T, F>
where
    T: ArrowPrimitiveType,
    F: Fn(&[u8]) -> Option<T::Native>,
{
    fn push(&mut self, rows: &[u8], row_len: usize) {
        for row in rows.chunks_exact(row_len) {
            let cell = row.get(self.field.clone());
            self.builder.append_option(cell.and_then(&self.read));
        }
    }

    fn finish(mut self: Box<Self>) -> ArrayRef {
        Arc::new(self.builder.finish())
    }
}

struct Text<W> {
    field: Range<usize>,
    write: W,
    builder: StringViewBuilder,
}

impl<W: FnMut(&[u8], &mut StringViewBuilder)> ColumnDecoder for Text<W> {
    fn push(&mut self, rows: &[u8], row_len: usize) {
        for row in rows.chunks_exact(row_len) {
            match row.get(self.field.clone()) {
                Some(cell) => (self.write)(cell, &mut self.builder),
                None => self.builder.append_null(),
            }
        }
    }

    fn finish(mut self: Box<Self>) -> ArrayRef {
        Arc::new(self.builder.finish())
    }
}

/// The columns of a read, decoded from rows of `row_len` bytes.
pub(crate) struct RowDecoder {
    columns: Vec<OutputColumn>,
    schema: SchemaRef,
    row_len: usize,
}

impl RowDecoder {
    pub(crate) fn new(columns: Vec<OutputColumn>, row_len: usize) -> Self {
        let fields: Vec<Field> = columns.iter().map(|c| c.field.clone()).collect();
        Self {
            columns,
            schema: Arc::new(Schema::new(fields)),
            row_len,
        }
    }

    pub(crate) fn schema(&self) -> SchemaRef {
        Arc::clone(&self.schema)
    }

    pub(crate) fn row_len(&self) -> usize {
        self.row_len
    }

    /// Start a batch of about `rows` rows.
    pub(crate) fn batch(&self, rows: usize) -> BatchBuilder<'_> {
        self.reporting_batch(rows, None)
    }

    /// [`Self::batch`] whose warnings are recorded in `diagnostics`.
    pub(crate) fn reporting_batch(
        &self,
        rows: usize,
        diagnostics: BatchDiagnostics,
    ) -> BatchBuilder<'_> {
        let new_decoder = |c: &OutputColumn| (c.new_decoder)(rows, diagnostics);
        BatchBuilder {
            decoder: self,
            columns: self.columns.iter().map(new_decoder).collect(),
            rows: 0,
        }
    }
}

/// A batch being decoded, from rows pushed in any number of pieces.
pub(crate) struct BatchBuilder<'a> {
    decoder: &'a RowDecoder,
    columns: Vec<Box<dyn ColumnDecoder>>,
    rows: usize,
}

impl BatchBuilder<'_> {
    /// Bytes of rows decoded column by column at a time: few enough to stay
    /// in the CPU's cache while every column passes over them.
    pub(crate) const BLOCK_BYTES: usize = 256 << 10;

    /// Decode `rows`: whole rows, one after another.
    pub(crate) fn push(&mut self, rows: &[u8]) {
        let row_len = self.decoder.row_len;
        if row_len == 0 {
            return;
        }
        let block_rows = (Self::BLOCK_BYTES / row_len).max(1);
        for block in rows.chunks(block_rows * row_len) {
            for column in &mut self.columns {
                column.push(block, row_len);
            }
            self.rows += block.len() / row_len;
        }
    }

    pub(crate) fn rows(&self) -> usize {
        self.rows
    }

    pub(crate) fn finish(self) -> ReadResult<RecordBatch> {
        let arrays = self.columns.into_iter().map(|c| c.finish()).collect();
        let options = RecordBatchOptions::new().with_row_count(Some(self.rows));
        Ok(RecordBatch::try_new_with_options(
            self.decoder.schema(),
            arrays,
            &options,
        )?)
    }
}

/// The positions in `names` of the columns a read asks for, in its order:
/// all of them if it names none.
pub(crate) fn select_columns(names: &[&str], opts: &ScanOptions) -> ReadResult<Vec<usize>> {
    let Some(selected) = opts.columns.as_deref().filter(|c| !c.is_empty()) else {
        return Ok((0..names.len()).collect());
    };
    let mut positions = HashMap::with_capacity(names.len());
    for (i, name) in names.iter().enumerate() {
        positions.entry(*name).or_insert(i);
    }
    selected
        .iter()
        .map(|name| {
            positions
                .get(name.as_str())
                .copied()
                .ok_or_else(|| ReadError::ColumnNotFound(name.clone()))
        })
        .collect()
}

/// For each of the `selected` columns, the name of the column of missing codes
/// that follows it, if the read asks for one and `can_have_codes`. Errors if
/// the file has a column of that name.
pub(crate) fn missing_code_columns(
    names: &[&str],
    selected: &[usize],
    opts: &ScanOptions,
    can_have_codes: impl Fn(usize) -> bool,
) -> ReadResult<Vec<Option<String>>> {
    let Some(codes) = &opts.missing_codes else {
        return Ok(vec![None; selected.len()]);
    };
    let file_names: HashSet<&str> = names.iter().copied().collect();
    let wanted: Option<HashSet<&str>> = codes
        .columns
        .as_ref()
        .map(|c| c.iter().map(String::as_str).collect());
    selected
        .iter()
        .map(|&i| {
            let name = names[i];
            if wanted.as_ref().is_some_and(|w| !w.contains(name)) || !can_have_codes(i) {
                return Ok(None);
            }
            let codes_name = format!("{name}{}", codes.suffix);
            if file_names.contains(codes_name.as_str()) {
                return Err(ReadError::Message(format!(
                    "can't add column '{codes_name}' for the missing values of '{name}': the \
                     file already has a column of that name"
                )));
            }
            Ok(Some(codes_name))
        })
        .collect()
}

/// The value labels of a numeric column.
#[derive(Debug, Clone, Default)]
pub(crate) struct NumberLabels(HashMap<u64, String>);

impl NumberLabels {
    fn key(value: f64) -> u64 {
        // `-0.0 + 0.0` is `0.0`: the two are one value.
        (value + 0.0).to_bits()
    }

    /// Append the label of `value`, or the number itself if it has none.
    /// `buf` is reused between values.
    pub(crate) fn append(&self, value: f64, buf: &mut String, out: &mut StringViewBuilder) {
        match self.0.get(&Self::key(value)) {
            Some(label) => out.append_value(label),
            None => append_number(value, buf, out),
        }
    }
}

impl FromIterator<(f64, String)> for NumberLabels {
    /// The last label of a value wins.
    fn from_iter<I: IntoIterator<Item = (f64, String)>>(labels: I) -> Self {
        Self(
            labels
                .into_iter()
                .map(|(value, label)| (Self::key(value), label))
                .collect(),
        )
    }
}

/// Append the text of `value`, `0` for `-0.0`. `buf` is reused between values.
pub(crate) fn append_number(value: f64, buf: &mut String, out: &mut StringViewBuilder) {
    buf.clear();
    // Writing to a String can't fail.
    let _ = write!(buf, "{}", value + 0.0);
    out.append_value(&*buf);
}

/// Decodes the text of one string column of a batch, counting the values with
/// malformed bytes.
pub(crate) struct TextDecoder {
    encoding: &'static Encoding,
    buf: String,
    tally: TextTally,
}

impl TextDecoder {
    pub(crate) fn new(encoding: &'static Encoding, tally: TextTally) -> Self {
        Self {
            encoding,
            buf: String::new(),
            tally,
        }
    }

    /// `bytes` before their first NUL. For formats where that isn't how a text
    /// ends, but which ReadStat reads so all the same: it is counted.
    pub(crate) fn up_to_nul<'a>(&mut self, bytes: &'a [u8]) -> &'a [u8] {
        let text = up_to_nul(bytes);
        self.tally.record_after_nul(text.len() < bytes.len());
        text
    }

    /// The text of `bytes` (see [`decode_field_into`]).
    pub(crate) fn decode<'a>(&'a mut self, bytes: &'a [u8]) -> &'a str {
        if self.encoding == encoding_rs::UTF_8
            || (bytes.is_ascii() && self.encoding.is_ascii_compatible())
        {
            if let Ok(text) = std::str::from_utf8(bytes) {
                return text;
            }
        }
        self.buf.clear();
        let malformed = decode_field_into(bytes, self.encoding, &mut self.buf);
        self.tally.record_invalid(malformed);
        &self.buf
    }
}

/// Helpers for tests that compare how a file is read.
#[cfg(test)]
pub(crate) mod test_utils {
    use super::Batches;
    use arrow_array::{Array, ArrayRef, RecordBatch};

    /// Every row of `batches`, however they are split: its cells as arrays of
    /// one value.
    pub(crate) fn rows(batches: Batches) -> Vec<Vec<ArrayRef>> {
        batches.flat_map(|b| batch_rows(&b.unwrap())).collect()
    }

    pub(crate) fn batch_rows(batch: &RecordBatch) -> Vec<Vec<ArrayRef>> {
        (0..batch.num_rows())
            .map(|row| batch.columns().iter().map(|c| c.slice(row, 1)).collect())
            .collect()
    }
}
