//! What a read returns, and how its columns are decoded.
//!
//! A format describes the columns of a read once, as [`OutputColumn`]s: each
//! has a name, an Arrow type and a way to decode its cells from the rows'
//! bytes. A [`RowDecoder`] holds them, and both the schema of the read and
//! its batches come from it, so the two can't disagree.

use crate::ScanOptions;
use crate::diagnostics::{DateTally, Diagnostics, TextFlaws, TextTally};
use crate::distinct::DistinctTexts;
use crate::encoding::TextEncoding;
use crate::error::{ReadError, ReadResult};
use crate::text_utils::{up_to_nul, valid_utf8};
use crate::times::TimeKind;
use crate::variables::label_field;
use ahash::RandomState;
use arrow_array::builder::{NullBufferBuilder, StringViewBuilder};
use arrow_array::types::{ArrowPrimitiveType, Float64Type};
use arrow_array::{
    ArrayRef, DictionaryArray, PrimitiveArray, RecordBatch, RecordBatchOptions, UInt32Array,
};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::ops::Range;
use std::sync::Arc;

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
/// have a place of their own: see [`RowDecoder::reporting_batch`].
pub(crate) type BatchDiagnostics<'a> = Option<&'a Arc<Diagnostics>>;

type NewDecoder =
    dyn Fn(Range<usize>, usize, BatchDiagnostics) -> Box<dyn ColumnDecoder> + Send + Sync;

/// A column of a read: `new_decoder` makes the decoder of a batch, given where
/// the column's cell is in a row, and the rows it will hold.
pub(crate) struct OutputColumn {
    field: Field,
    cell: Range<usize>,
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
            cell: field,
            new_decoder: Box::new(move |cell, rows, _| {
                Box::new(Values::<T, _> {
                    field: cell,
                    read: read.clone(),
                    values: Vec::with_capacity(rows),
                    nulls: NullBufferBuilder::new(rows),
                })
            }),
        }
    }

    /// A column of dates: `read` returns the days of a cell, or the other
    /// periods that it counts, as they are stored, and `since_1970` turns them
    /// into whole days since 1970-01-01. The tally that `new_tally` makes for a
    /// batch counts those with a fraction, which is left out.
    pub(crate) fn dates(
        name: impl Into<String>,
        field: Range<usize>,
        new_tally: impl Fn(BatchDiagnostics) -> DateTally + Send + Sync + 'static,
        read: impl Fn(&[u8]) -> Option<f64> + Clone + Send + Sync + 'static,
        since_1970: impl Fn(f64) -> Option<f64> + Clone + Send + Sync + 'static,
    ) -> Self {
        Self {
            field: TimeKind::Date.mark(Field::new(name, DataType::Float64, true)),
            cell: field,
            new_decoder: Box::new(move |cell, rows, diagnostics| {
                let mut tally = new_tally(diagnostics);
                let (read, since_1970) = (read.clone(), since_1970.clone());
                Box::new(Values::<Float64Type, _> {
                    field: cell,
                    read: move |cell: &[u8]| {
                        let stored = read(cell)?;
                        tally.record(stored);
                        since_1970(stored)
                    },
                    values: Vec::with_capacity(rows),
                    nulls: NullBufferBuilder::new(rows),
                })
            }),
        }
    }

    /// [`Self::values`] of times other than dates (see [`Self::dates`]), which
    /// `read` returns as `kind` says.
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

    /// A numeric column as the `labels` of the values that `read` returns, or
    /// as their text for those that have none.
    pub(crate) fn labelled(
        name: impl Into<String>,
        field: Range<usize>,
        labels: Arc<NumberLabels>,
        read: impl Fn(&[u8]) -> Option<f64> + Clone + Send + Sync + 'static,
    ) -> Self {
        let new_read = move || {
            let read = read.clone();
            move |cell: &[u8]| read(cell).map(NumberLabels::key)
        };
        Self::keyed(name, field, new_read, move |key, buf, out| {
            labels.append(f64::from_bits(key), buf, out);
        })
    }

    /// A text column in which many cells have the same text: `new_read` makes
    /// the closure that returns the key of the text of each cell of a batch,
    /// `None` for null, and `write` appends the text of a key, with a buffer
    /// that it can use. The column is a dictionary, so that each text is only
    /// made once per batch. A row too short for the cell is null.
    pub(crate) fn keyed<R, W>(
        name: impl Into<String>,
        field: Range<usize>,
        new_read: impl Fn() -> R + Send + Sync + 'static,
        write: W,
    ) -> Self
    where
        R: FnMut(&[u8]) -> Option<u64> + 'static,
        W: Fn(u64, &mut String, &mut StringViewBuilder) + Send + Sync + 'static,
    {
        let write = Arc::new(write);
        Self {
            field: text_field(name),
            cell: field,
            new_decoder: Box::new(move |cell, rows, _| {
                Box::new(Keyed {
                    field: cell,
                    read: new_read(),
                    write: Arc::clone(&write),
                    codes: HashMap::default(),
                    // Most columns have a few labels, much shorter in all than
                    // the 8 KB it would allocate by default.
                    texts: StringViewBuilder::with_capacity(0).with_fixed_block_size(512),
                    recent: [None; RECENT_KEYS],
                    keys: Vec::with_capacity(rows),
                    nulls: NullBufferBuilder::new(rows),
                    buf: String::new(),
                })
            }),
        }
    }

    /// The column, of a variable with this `label`.
    pub(crate) fn with_label(self, label: Option<&str>) -> Self {
        Self {
            field: label_field(self.field, label),
            ..self
        }
    }

    /// A text column: `new_writer` makes the closure that appends the text of a
    /// cell, the `field` bytes of a row, to those of a batch, or null, and
    /// returns what is wrong with it, for the tally that `new_tally` makes. The
    /// closure is per batch, so it can hold buffers. Cells that `trim` leaves
    /// the same bytes of have the same text, so that each text is only made
    /// once per batch: the column is a dictionary. A row too short for the cell
    /// is null.
    pub(crate) fn text<W>(
        name: impl Into<String>,
        field: Range<usize>,
        trim: fn(&[u8]) -> &[u8],
        new_tally: impl Fn(BatchDiagnostics) -> TextTally + Send + Sync + 'static,
        new_writer: impl Fn() -> W + Send + Sync + 'static,
    ) -> Self
    where
        W: FnMut(&[u8], &mut StringViewBuilder) -> TextFlaws + 'static,
    {
        Self {
            field: text_field(name),
            cell: field,
            new_decoder: Box::new(move |cell, rows, diagnostics| {
                Box::new(Text {
                    field: cell,
                    trim,
                    write: new_writer(),
                    texts: DistinctTexts::new(rows),
                    flawed: Vec::new(),
                    tally: new_tally(diagnostics),
                })
            }),
        }
    }
}

/// The field of a text column, whose cells refer to its distinct texts.
pub(crate) fn text_field(name: impl Into<String>) -> Field {
    Field::new_dictionary(name, DataType::UInt32, DataType::Utf8View, true)
}

const RECENT_KEYS: usize = 32;

/// Where in [`Keyed::recent`] `key` is, if it is there. Its bits are mixed, as
/// those of small whole numbers only differ in a few of the highest.
#[inline]
fn recent_slot(key: u64) -> usize {
    const BITS: u32 = RECENT_KEYS.ilog2();
    (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (u64::BITS - BITS)) as usize
}

struct Keyed<R, W> {
    field: Range<usize>,
    read: R,
    write: Arc<W>,
    /// Where in `texts` the text of each key so far is.
    codes: HashMap<u64, u32, RandomState>,
    texts: StringViewBuilder,
    /// Keys seen lately and their codes, each at its [`recent_slot`]: most
    /// columns have few keys, which are then found without `codes`.
    recent: [Option<(u64, u32)>; RECENT_KEYS],
    keys: Vec<u32>,
    nulls: NullBufferBuilder,
    buf: String,
}

impl<R, W> Keyed<R, W>
where
    W: Fn(u64, &mut String, &mut StringViewBuilder),
{
    #[inline]
    fn code(&mut self, key: u64) -> u32 {
        let slot = recent_slot(key);
        if let Some((recent, code)) = self.recent[slot]
            && recent == key
        {
            return code;
        }
        let next = self.codes.len() as u32;
        let code = *self.codes.entry(key).or_insert(next);
        if code == next {
            (self.write)(key, &mut self.buf, &mut self.texts);
        }
        self.recent[slot] = Some((key, code));
        code
    }
}

impl<R, W> ColumnDecoder for Keyed<R, W>
where
    R: FnMut(&[u8]) -> Option<u64>,
    W: Fn(u64, &mut String, &mut StringViewBuilder),
{
    fn push(&mut self, rows: &[u8], row_len: usize) {
        // As many rows at a time as a word has bits, for which are not null.
        for rows in rows.chunks(64 * row_len) {
            let mut valid = 0_u64;
            for (i, row) in rows.chunks_exact(row_len).enumerate() {
                let key = row.get(self.field.clone()).and_then(&mut self.read);
                valid |= u64::from(key.is_some()) << i;
                let code = key.map_or(0, |key| self.code(key));
                self.keys.push(code);
            }
            self.nulls.append_word(valid, rows.len() / row_len);
        }
    }

    fn finish(mut self: Box<Self>) -> ArrayRef {
        let keys = UInt32Array::new(self.keys.into(), self.nulls.finish());
        Arc::new(DictionaryArray::new(keys, Arc::new(self.texts.finish())))
    }
}

struct Values<T: ArrowPrimitiveType, F> {
    field: Range<usize>,
    read: F,
    values: Vec<T::Native>,
    nulls: NullBufferBuilder,
}

impl<T, F> ColumnDecoder for Values<T, F>
where
    T: ArrowPrimitiveType,
    F: FnMut(&[u8]) -> Option<T::Native>,
{
    fn push(&mut self, rows: &[u8], row_len: usize) {
        // As many rows at a time as a word has bits, for which are not null.
        for rows in rows.chunks(64 * row_len) {
            let mut valid = 0_u64;
            let cells = rows.chunks_exact(row_len).enumerate().map(|(i, row)| {
                let value = row.get(self.field.clone()).and_then(&mut self.read);
                valid |= u64::from(value.is_some()) << i;
                value.unwrap_or_default()
            });
            self.values.extend(cells);
            self.nulls.append_word(valid, rows.len() / row_len);
        }
    }

    fn finish(mut self: Box<Self>) -> ArrayRef {
        let nulls = self.nulls.finish();
        Arc::new(PrimitiveArray::<T>::new(self.values.into(), nulls))
    }
}

struct Text<W> {
    field: Range<usize>,
    trim: fn(&[u8]) -> &[u8],
    write: W,
    texts: DistinctTexts,
    /// The codes of the texts that have flaws.
    flawed: Vec<(u32, TextFlaws)>,
    tally: TextTally,
}

impl<W> ColumnDecoder for Text<W>
where
    W: FnMut(&[u8], &mut StringViewBuilder) -> TextFlaws,
{
    fn push(&mut self, rows: &[u8], row_len: usize) {
        for row in rows.chunks_exact(row_len) {
            let Some(cell) = row.get(self.field.clone()) else {
                self.texts.push_null();
                continue;
            };
            self.texts.push((self.trim)(cell), |code, out| {
                let flaws = (self.write)(cell, out);
                if flaws != TextFlaws::default() {
                    self.flawed.push((code, flaws));
                }
            });
        }
    }

    fn finish(mut self: Box<Self>) -> ArrayRef {
        if !self.flawed.is_empty() {
            let cells = self.texts.cells_per_code();
            for (code, flaws) in self.flawed {
                self.tally.record(flaws, cells[code as usize]);
            }
        }
        self.texts.finish()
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

    /// From now on, decode rows of only the bytes that a column needs, one
    /// after another. Returns where these are in the rows there were: ranges
    /// in ascending order, with others between them.
    pub(crate) fn keep_only_cells(&mut self) -> Vec<Range<usize>> {
        let mut cells: Vec<Range<usize>> = self.columns.iter().map(|c| c.cell.clone()).collect();
        cells.sort_by_key(|cell| cell.start);
        // Each with where it is in the shorter rows.
        let mut kept: Vec<(Range<usize>, usize)> = Vec::new();
        let mut row_len = 0;
        for cell in cells {
            match kept.last_mut() {
                Some((range, _)) if cell.start <= range.end => {
                    row_len += cell.end.saturating_sub(range.end);
                    range.end = range.end.max(cell.end);
                }
                _ => {
                    kept.push((cell.clone(), row_len));
                    row_len += cell.len();
                }
            }
        }
        for column in &mut self.columns {
            let cell = &mut column.cell;
            let i = kept.partition_point(|(range, _)| range.start <= cell.start) - 1;
            let (range, start) = &kept[i];
            let start = start + (cell.start - range.start);
            *cell = start..start + cell.len();
        }
        self.row_len = row_len;
        kept.into_iter().map(|(range, _)| range).collect()
    }

    pub(crate) fn schema(&self) -> SchemaRef {
        Arc::clone(&self.schema)
    }

    pub(crate) fn row_len(&self) -> usize {
        self.row_len
    }

    /// The rows to decode column by column at a time: few enough to stay in
    /// the CPU's cache while every column passes over them, but no fewer than
    /// make it worthwhile to start with a column.
    pub(crate) fn block_rows(&self) -> usize {
        const BLOCK_BYTES: usize = 256 << 10;
        const MIN_ROWS: usize = 64;
        (BLOCK_BYTES / self.row_len.max(1)).max(MIN_ROWS)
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
        let new_decoder = |c: &OutputColumn| (c.new_decoder)(c.cell.clone(), rows, diagnostics);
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
    /// Decode `rows`: whole rows, one after another.
    pub(crate) fn push(&mut self, rows: &[u8]) {
        let row_len = self.decoder.row_len;
        if row_len == 0 {
            return;
        }
        let block_rows = self.decoder.block_rows();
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
/// all of them if it names none. Errors if another column has the name of one
/// of them: which one is meant isn't known, and a data frame can't hold both.
pub(crate) fn select_columns(names: &[&str], opts: &ScanOptions) -> ReadResult<Vec<usize>> {
    let mut positions = HashMap::with_capacity(names.len());
    let mut repeated = HashSet::new();
    for (i, &name) in names.iter().enumerate() {
        if positions.insert(name, i).is_some() {
            repeated.insert(name);
        }
    }
    let position = |name: &str| {
        if repeated.contains(name) {
            return Err(ReadError::RepeatedColumn(name.to_string()));
        }
        let position = positions.get(name).copied();
        position.ok_or_else(|| ReadError::UnknownColumn(name.to_string()))
    };
    match opts.columns.as_deref() {
        None | Some([]) => names.iter().map(|name| position(name)).collect(),
        Some(selected) => selected.iter().map(|name| position(name)).collect(),
    }
}

/// For each of the `selected` columns, the name of the column of missing codes
/// that follows it, if the read asks for one and `can_have_codes`. Errors if
/// the file has a column of that name, or if the read asks for the codes of a
/// column that isn't selected or can't have any.
pub(crate) fn missing_code_columns(
    names: &[&str],
    selected: &[usize],
    opts: &ScanOptions,
    can_have_codes: impl Fn(usize) -> bool,
) -> ReadResult<Vec<Option<String>>> {
    let Some(codes) = &opts.missing_codes else {
        return Ok(vec![None; selected.len()]);
    };
    let with_codes: HashSet<usize> = match &codes.columns {
        None => selected
            .iter()
            .copied()
            .filter(|&i| can_have_codes(i))
            .collect(),
        Some(wanted) => {
            let positions: HashMap<&str, usize> = selected.iter().map(|&i| (names[i], i)).collect();
            let position = |name: &String| match positions.get(name.as_str()) {
                None => Err(ReadError::UnknownColumn(name.clone())),
                Some(&i) if !can_have_codes(i) => Err(ReadError::NoMissingCodes(name.clone())),
                Some(&i) => Ok(i),
            };
            wanted.iter().map(position).collect::<ReadResult<_>>()?
        }
    };
    let file_names: HashSet<&str> = names.iter().copied().collect();
    selected
        .iter()
        .map(|i| {
            if !with_codes.contains(i) {
                return Ok(None);
            }
            let name = names[*i];
            let codes_name = format!("{name}{}", codes.suffix);
            if file_names.contains(codes_name.as_str()) {
                return Err(ReadError::MissingCodesName {
                    column: name.to_string(),
                    codes_name,
                });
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

    /// Whether the column is read as these labels, given which numbers are null
    /// in it: not if only those have labels, as no cell would show one.
    pub(crate) fn apply(&self, is_null: impl Fn(f64) -> bool) -> bool {
        self.0.is_empty() || self.0.keys().any(|&key| !is_null(f64::from_bits(key)))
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

/// Append `label`, that of `value`, or the text `value` itself if it has none.
/// If `null_if_empty`, an empty text is null, unless it has a label: that says
/// what it means.
#[inline]
pub(crate) fn append_text(
    value: &str,
    label: Option<&str>,
    null_if_empty: bool,
    out: &mut StringViewBuilder,
) {
    let text = label.unwrap_or(value);
    if null_if_empty && value.is_empty() && text.is_empty() {
        out.append_null();
    } else {
        out.append_value(text);
    }
}

/// Decodes the text of the cells of a string column.
pub(crate) struct TextDecoder {
    encoding: TextEncoding,
    buf: String,
    flaws: TextFlaws,
}

impl TextDecoder {
    pub(crate) fn new(encoding: TextEncoding) -> Self {
        Self {
            encoding,
            buf: String::new(),
            flaws: TextFlaws::default(),
        }
    }

    /// What was wrong with the text decoded since this was last asked.
    pub(crate) fn take_flaws(&mut self) -> TextFlaws {
        std::mem::take(&mut self.flaws)
    }

    /// `bytes` before their first NUL. For formats where that isn't how a text
    /// ends, but which ReadStat reads so all the same: it is a flaw.
    pub(crate) fn up_to_nul<'a>(&mut self, bytes: &'a [u8]) -> &'a [u8] {
        let text = up_to_nul(bytes);
        self.flaws.after_nul |= text.len() < bytes.len();
        text
    }

    /// The text of `bytes` (see [`TextEncoding::decode_into`]).
    pub(crate) fn decode<'a>(&'a mut self, bytes: &'a [u8]) -> &'a str {
        if (self.encoding == TextEncoding::UTF_8 || self.encoding.is_ascii(bytes))
            && let Some(text) = valid_utf8(bytes)
        {
            return text;
        }
        self.buf.clear();
        self.flaws
            .add(self.encoding.decode_into(bytes, &mut self.buf));
        &self.buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MissingCodeOptions;
    use crate::diagnostics::WarningKind;
    use crate::text_utils::trim_trailing_pad;
    use arrow_array::StringViewArray;
    use arrow_array::cast::AsArray;
    use arrow_array::types::UInt32Type;

    fn error<T: std::fmt::Debug>(result: ReadResult<T>) -> String {
        result.unwrap_err().to_string()
    }

    fn select(names: &[&str], columns: &[&str]) -> ReadResult<Vec<usize>> {
        let opts = ScanOptions {
            columns: Some(columns.iter().map(|name| name.to_string()).collect()),
            ..ScanOptions::default()
        };
        select_columns(names, &opts)
    }

    #[test]
    fn labels_are_numbered_by_the_values_of_a_batch() {
        let labels: NumberLabels = [(1.0, "one"), (0.0, "zero"), (9.0, "unused")]
            .map(|(value, label)| (value, label.to_string()))
            .into_iter()
            .collect();
        let read = |cell: &[u8]| {
            let value = f64::from_le_bytes(cell.try_into().ok()?);
            (!value.is_nan()).then_some(value)
        };
        let column = OutputColumn::labelled("x", 0..8, Arc::new(labels), read);
        let decoder = RowDecoder::new(vec![column], 8);

        for (values, texts, keys) in [
            (
                [1.0, f64::NAN, 2.5, 1.0, 0.0, -0.0],
                &["one", "2.5", "zero"][..],
                [Some(0), None, Some(1), Some(0), Some(2), Some(2)],
            ),
            // Another batch starts anew.
            ([0.0; 6], &["zero"], [Some(0); 6]),
            ([f64::NAN; 6], &[], [None; 6]),
        ] {
            let mut batch = decoder.batch(6);
            // In two pieces.
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            batch.push(&bytes[..16]);
            batch.push(&bytes[16..]);
            let batch = batch.finish().unwrap();
            let column = batch.column(0).as_dictionary::<UInt32Type>();
            let found: Vec<&str> = column.values().as_string_view().iter().flatten().collect();
            assert_eq!(found, texts);
            assert_eq!(column.keys().iter().collect::<Vec<_>>(), keys);
        }
    }

    #[test]
    fn more_values_than_are_remembered_have_their_own_labels() {
        let read = |cell: &[u8]| {
            let value = f64::from_le_bytes(cell.try_into().ok()?);
            (!value.is_nan()).then_some(value)
        };
        for n_labels in [2, RECENT_KEYS, 10 * RECENT_KEYS] {
            let labels = (0..n_labels).map(|i| (i as f64, format!("label {i}")));
            let column = OutputColumn::labelled("x", 0..8, Arc::new(labels.collect()), read);
            let decoder = RowDecoder::new(vec![column], 8);
            // In an order in which they push each other out, some missing.
            let rows: Vec<Option<usize>> = (0..2000_usize)
                .map(|i| (i % 7 != 3).then_some(i * i % n_labels))
                .collect();
            let bytes: Vec<u8> = rows
                .iter()
                .flat_map(|row| row.map_or(f64::NAN, |i| i as f64).to_le_bytes())
                .collect();

            let mut batch = decoder.batch(rows.len());
            // Pieces of 100 rows, which aren't a multiple of 64.
            for piece in bytes.chunks(8 * 100) {
                batch.push(piece);
            }
            let batch = batch.finish().unwrap();
            let column = batch.column(0).as_dictionary::<UInt32Type>();
            let texts = column.downcast_dict::<StringViewArray>().unwrap();
            let expected = rows.iter().map(|row| row.map(|i| format!("label {i}")));
            let texts = texts.into_iter().map(|text| text.map(str::to_string));
            assert!(texts.eq(expected), "{n_labels} labels");
        }
    }

    #[test]
    fn rows_can_be_cut_down_to_the_cells_of_columns() {
        let column = |cell: Range<usize>| {
            let tally = |_: BatchDiagnostics| TextTally::default();
            OutputColumn::text(
                "x",
                cell,
                |cell| cell,
                tally,
                || {
                    |cell: &[u8], out: &mut StringViewBuilder| {
                        out.append_value(std::str::from_utf8(cell).unwrap());
                        TextFlaws::default()
                    }
                },
            )
        };
        let decoded = |decoder: &RowDecoder, rows: &[u8]| {
            let mut batch = decoder.batch(2);
            batch.push(rows);
            batch.finish().unwrap()
        };
        // In any order, next to each other, the same, and one inside another.
        let cells = [7..9, 2..4, 4..5, 2..4, 0..1, 11..15, 12..13];
        let mut decoder = RowDecoder::new(cells.map(column).into(), 16);
        let expected = decoded(&decoder, b"0123456789abcdefABCDEFGHIJKLMNOP");

        let kept = decoder.keep_only_cells();
        assert_eq!(kept, [0..1, 2..5, 7..9, 11..15]);
        assert_eq!(decoder.row_len(), 10);
        assert_eq!(decoded(&decoder, b"023478bcdeACDEHILMNO"), expected);
        let first = expected.column(0).as_dictionary::<UInt32Type>();
        let first = first.downcast_dict::<StringViewArray>().unwrap();
        assert_eq!(
            first.into_iter().collect::<Vec<_>>(),
            [Some("78"), Some("HI")]
        );
    }

    #[test]
    fn a_flaw_is_counted_for_each_cell_that_has_it() {
        let new_tally = |diagnostics: BatchDiagnostics| {
            TextTally::new(diagnostics, 0, "x", TextEncoding::UTF_8)
        };
        let column = OutputColumn::text("x", 0..3, trim_trailing_pad, new_tally, || {
            let mut text = TextDecoder::new(TextEncoding::UTF_8);
            move |cell: &[u8], out: &mut StringViewBuilder| {
                let cell = text.up_to_nul(trim_trailing_pad(cell));
                out.append_value(text.decode(cell));
                text.take_flaws()
            }
        });
        let decoder = RowDecoder::new(vec![column], 3);
        let diagnostics = Arc::new(Diagnostics::new());
        let mut batch = decoder.reporting_batch(8, Some(&diagnostics));
        // Two are malformed, three have text after a NUL, and one has both.
        batch.push(b"a  \xFFb a\0bab \xFFb a\0ba\0b\xFF\0b");
        let batch = batch.finish().unwrap();
        let column = batch.column(0).as_dictionary::<UInt32Type>();
        let texts = column.downcast_dict::<StringViewArray>().unwrap();
        assert_eq!(
            texts.into_iter().flatten().collect::<Vec<_>>(),
            [
                "a",
                "\u{FFFD}b",
                "a",
                "ab",
                "\u{FFFD}b",
                "a",
                "a",
                "\u{FFFD}"
            ]
        );
        let reports = diagnostics.take();
        let counts = reports.iter().map(|report| match &report.kind {
            WarningKind::InvalidText { .. } => ("invalid", report.count),
            WarningKind::TextAfterNul { .. } => ("after NUL", report.count),
            other => panic!("{other:?}"),
        });
        let mut counts: Vec<_> = counts.collect();
        counts.sort_unstable();
        assert_eq!(counts, [("after NUL", 4), ("invalid", 3)]);
    }

    #[test]
    fn columns_are_selected_in_the_order_asked_for() {
        assert_eq!(select(&["a", "b", "c"], &["c", "a"]).unwrap(), [2, 0]);
        assert_eq!(select(&["a", "b", "c"], &[]).unwrap(), [0, 1, 2]);
        let error = error(select(&["a", "b"], &["a", "z"]));
        assert_eq!(error, "the file has no column named \"z\"");
    }

    #[test]
    fn a_repeated_name_is_an_error_if_it_is_selected() {
        let names = ["a", "b", "a"];
        let repeated = "the file has more than one column named \"a\"";
        assert_eq!(error(select(&names, &["b", "a"])), repeated);
        assert_eq!(error(select(&names, &[])), repeated);
        assert_eq!(select(&names, &["b"]).unwrap(), [1]);
    }

    /// The columns of missing codes for the `wanted` columns (all if `None`)
    /// of `names`, of which only `x` and `y` can have codes.
    fn codes(names: &[&str], wanted: Option<&[&str]>) -> ReadResult<Vec<Option<String>>> {
        let opts = ScanOptions {
            missing_codes: Some(MissingCodeOptions {
                columns: wanted.map(|w| w.iter().map(|name| name.to_string()).collect()),
                suffix: "_missing".to_string(),
            }),
            ..ScanOptions::default()
        };
        let selected = select_columns(names, &opts)?;
        missing_code_columns(names, &selected, &opts, |i| ["x", "y"].contains(&names[i]))
    }

    #[test]
    fn missing_codes_are_added_for_the_columns_that_can_have_them() {
        let names = ["x", "text", "y"];
        let (x, y) = (Some("x_missing".to_string()), Some("y_missing".to_string()));
        assert_eq!(codes(&names, None).unwrap(), [x, None, y.clone()]);
        assert_eq!(codes(&names, Some(&["y"])).unwrap(), [None, None, y]);
    }

    #[test]
    fn missing_codes_of_a_column_that_cannot_have_them_are_an_error() {
        let names = ["x", "text", "text_missing"];
        assert!(error(codes(&names, Some(&["text"]))).contains("\"text\" can't have"));
        assert!(error(codes(&names, Some(&["z"]))).contains("no column named \"z\""));
    }

    #[test]
    fn a_column_named_like_the_missing_codes_of_another_is_an_error() {
        let names = ["x", "y", "x_missing"];
        assert!(error(codes(&names, None)).contains("has a column named \"x_missing\""));
        assert_eq!(codes(&names, Some(&["y"])).unwrap().len(), 3);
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
