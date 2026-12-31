//! Joining the batches of a read, for a stream, into larger ones.
//!
//! The wider the rows of a file, the fewer are in a batch, down to a few
//! hundred for tens of thousands of columns. Each column of each batch has
//! memory of its own, with some to manage it, and so it has in the packages that
//! take the stream: of so few rows, that would be more than the data.

use std::ops::Range;
use std::sync::Arc;

use ahash::RandomState;
use arrow_array::builder::{NullBufferBuilder, make_view};
use arrow_array::cast::AsArray;
use arrow_array::types::{
    ArrowPrimitiveType, Date32Type, DurationMicrosecondType, Float32Type, Float64Type, Int8Type,
    Int16Type, Int32Type, Int64Type, Time64MicrosecondType, TimestampMicrosecondType, UInt32Type,
};
use arrow_array::{Array, ArrayRef, DictionaryArray, PrimitiveArray, StringViewArray};
use arrow_schema::{ArrowError, DataType, TimeUnit};
use hashbrown::HashTable;

/// A column that those of the batches are appended to, one after another.
pub struct MergedColumn {
    cells: Box<dyn Cells>,
    nulls: NullBufferBuilder,
}

impl MergedColumn {
    /// Of `data_type`, a type of the stream, with memory for `rows` cells.
    pub fn new(data_type: &DataType, rows: usize) -> Result<Self, ArrowError> {
        fn numbers<T: ArrowPrimitiveType>(data_type: &DataType, rows: usize) -> Box<dyn Cells> {
            Box::new(Numbers::<T> {
                values: with_room(rows),
                data_type: data_type.clone(),
            })
        }
        let new = match data_type {
            DataType::Int8 => numbers::<Int8Type>,
            DataType::Int16 => numbers::<Int16Type>,
            DataType::Int32 => numbers::<Int32Type>,
            DataType::Int64 => numbers::<Int64Type>,
            DataType::Float32 => numbers::<Float32Type>,
            DataType::Float64 => numbers::<Float64Type>,
            DataType::Date32 => numbers::<Date32Type>,
            DataType::Timestamp(TimeUnit::Microsecond, _) => numbers::<TimestampMicrosecondType>,
            DataType::Time64(TimeUnit::Microsecond) => numbers::<Time64MicrosecondType>,
            DataType::Duration(TimeUnit::Microsecond) => numbers::<DurationMicrosecondType>,
            DataType::Utf8View => |_: &DataType, rows| Box::new(Texts::new(rows)) as Box<dyn Cells>,
            other => {
                let message = format!("columns of {other} can't be merged");
                return Err(ArrowError::NotYetImplemented(message));
            }
        };
        Ok(Self {
            cells: new(data_type, rows),
            nulls: NullBufferBuilder::new(rows),
        })
    }

    /// Append `column`: a dictionary, if the type is text, or else an array of
    /// the type.
    pub fn push(&mut self, column: &dyn Array) {
        self.cells.push(column);
        match column.logical_nulls() {
            Some(nulls) => self.nulls.append_buffer(&nulls),
            None => self.nulls.append_n_non_nulls(column.len()),
        }
    }

    pub fn finish(mut self) -> ArrayRef {
        self.cells.finish(self.nulls)
    }
}

/// An empty `Vec` with room for `n` items, if there is that much memory: a
/// damaged file can have fewer rows than it says, and what is pushed makes room
/// for itself.
fn with_room<T>(n: usize) -> Vec<T> {
    let mut items = Vec::new();
    let _ = items.try_reserve_exact(n);
    items
}

/// The cells of a [`MergedColumn`], less which of them are null.
trait Cells: Send {
    fn push(&mut self, column: &dyn Array);

    fn finish(&mut self, nulls: NullBufferBuilder) -> ArrayRef;
}

struct Numbers<T: ArrowPrimitiveType> {
    values: Vec<T::Native>,
    data_type: DataType,
}

impl<T: ArrowPrimitiveType> Cells for Numbers<T> {
    fn push(&mut self, column: &dyn Array) {
        let column = column.as_primitive::<T>();
        self.values.extend_from_slice(column.values());
    }

    fn finish(&mut self, nulls: NullBufferBuilder) -> ArrayRef {
        let values = std::mem::take(&mut self.values);
        let column = PrimitiveArray::<T>::new(values.into(), nulls.build());
        Arc::new(column.with_data_type(self.data_type.clone()))
    }
}

/// Text, of which each that is too long to be in its view is kept once,
/// whatever number of batches have it.
struct Texts {
    views: Vec<u128>,
    /// The bytes of the long texts. More are added to the last block.
    blocks: Vec<Vec<u8>>,
    /// The views of the long texts.
    seen: HashTable<u128>,
    hasher: RandomState,
}

impl Texts {
    /// The longest text that its view holds.
    const MAX_INLINE: u32 = 12;

    /// The size of a block, unless a text is longer: views can only tell places
    /// in the first 2 GB of one.
    const BLOCK_BYTES: usize = 1 << 20;

    fn new(rows: usize) -> Self {
        Self {
            views: with_room(rows),
            blocks: Vec::new(),
            seen: HashTable::new(),
            hasher: RandomState::with_seeds(1, 2, 3, 4),
        }
    }

    /// The view here of `text`, which `view` is of elsewhere.
    fn view_of(&mut self, view: u128, text: &[u8]) -> u128 {
        if view as u32 <= Self::MAX_INLINE {
            return view;
        }
        let Self {
            blocks,
            seen,
            hasher,
            ..
        } = self;
        let hash = hasher.hash_one(text);
        // Views begin with the length and the first bytes of the text.
        let known = seen.find(hash, |&known| {
            known as u64 == view as u64 && text_of(known, blocks) == text
        });
        if let Some(&known) = known {
            return known;
        }

        match blocks.last_mut() {
            Some(block) if block.len() + text.len() <= Self::BLOCK_BYTES => {
                block.extend_from_slice(text);
            }
            _ => blocks.push(text.to_vec()),
        }
        let block = blocks.len() - 1;
        let start = blocks[block].len() - text.len();
        let view = make_view(text, block as u32, start as u32);
        seen.insert_unique(hash, view, |&known| hasher.hash_one(text_of(known, blocks)));
        view
    }
}

/// The text of `view`, one that isn't in the view itself.
fn text_of(view: u128, blocks: &[Vec<u8>]) -> &[u8] {
    let part = |bits: u32| (view >> bits) as u32 as usize;
    let place: Range<usize> = part(96)..part(96) + part(0);
    &blocks[part(64)][place]
}

impl Cells for Texts {
    fn push(&mut self, column: &dyn Array) {
        let column: &DictionaryArray<UInt32Type> = column.as_dictionary();
        let texts = column.values().as_string_view();
        let views: Vec<u128> = texts
            .views()
            .iter()
            .enumerate()
            .map(|(i, &view)| self.view_of(view, texts.value(i).as_bytes()))
            .collect();
        let keys = column.keys().values().iter();
        // Null cells can have a key that no text has. 0 is the empty text.
        self.views
            .extend(keys.map(|&key| views.get(key as usize).copied().unwrap_or(0)));
    }

    fn finish(&mut self, nulls: NullBufferBuilder) -> ArrayRef {
        let views = std::mem::take(&mut self.views).into();
        let blocks = std::mem::take(&mut self.blocks);
        let blocks = blocks.into_iter().map(|block| block.into()).collect();
        // SAFETY: the views are those of `view_of()`: either of a text that is
        // in the view, copied from an array of text, or made for a text whose
        // bytes, all those of one of an array of text, are at that place of that
        // block. There is one for each cell, as there are `nulls`.
        let column = unsafe { StringViewArray::new_unchecked(views, blocks, nulls.build()) };
        Arc::new(column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::UInt32Array;

    /// Batches of cells with these texts, each its own in the dictionary,
    /// merged.
    fn merged(batches: &[&[&str]]) -> StringViewArray {
        let mut column = MergedColumn::new(&DataType::Utf8View, 0).unwrap();
        for texts in batches {
            let keys = UInt32Array::from_iter_values(0..texts.len() as u32);
            let texts = StringViewArray::from_iter_values(texts.iter());
            column.push(&DictionaryArray::new(keys, Arc::new(texts)));
        }
        let column = column.finish();
        column.to_data().validate_full().unwrap();
        column.as_string_view().clone()
    }

    fn block_sizes(column: &StringViewArray) -> Vec<usize> {
        column.data_buffers().iter().map(|b| b.len()).collect()
    }

    /// Expect that batches of these four cells merged have them all.
    fn expect_merged<T: ArrowPrimitiveType>(data_type: DataType, cells: [Option<T::Native>; 4]) {
        let array = |cells: &[Option<T::Native>]| {
            PrimitiveArray::<T>::from_iter(cells.iter().copied()).with_data_type(data_type.clone())
        };
        let mut column = MergedColumn::new(&data_type, 4).unwrap();
        for batch in [&cells[..1], &[], &cells[1..]] {
            column.push(&array(batch));
        }
        let column = column.finish();
        assert_eq!(column.data_type(), &data_type);
        assert_eq!(column.as_primitive::<T>(), &array(&cells));
    }

    #[test]
    fn numbers_of_every_type_are_merged() {
        let micros = TimeUnit::Microsecond;
        let integers = [Some(1), None, Some(i64::MIN), Some(i64::MAX)];
        expect_merged::<Int8Type>(DataType::Int8, [Some(-128), None, Some(1), Some(127)]);
        expect_merged::<Int16Type>(DataType::Int16, [None, Some(-300), Some(0), None]);
        expect_merged::<Int32Type>(DataType::Int32, [Some(70_000), None, None, Some(-1)]);
        expect_merged::<Int64Type>(DataType::Int64, integers);
        expect_merged::<Float32Type>(DataType::Float32, [Some(0.1), None, Some(-2.5), None]);
        expect_merged::<Float64Type>(DataType::Float64, [None, None, Some(0.1), Some(1e300)]);
        expect_merged::<Date32Type>(DataType::Date32, [Some(-1), Some(20_000), None, Some(0)]);
        let datetime = DataType::Timestamp(micros, Some("UTC".into()));
        expect_merged::<TimestampMicrosecondType>(datetime, integers);
        expect_merged::<Time64MicrosecondType>(DataType::Time64(micros), integers);
        expect_merged::<DurationMicrosecondType>(DataType::Duration(micros), integers);
    }

    #[test]
    fn long_texts_of_several_batches_are_kept_once() {
        let batches: [&[&str]; 3] = [
            &["thirteen byte", "twelve bytes", "thirteen more"],
            &["thirteen more", ""],
            // Begins as another, and is as long.
            &["thirteen bite", "thirteen byte"],
        ];
        let column = merged(&batches);
        let texts: Vec<&str> = column.iter().flatten().collect();
        assert_eq!(texts, batches.concat());
        assert_eq!(block_sizes(&column), [3 * 13]);
    }

    #[test]
    fn a_column_without_long_texts_has_no_blocks() {
        assert!(block_sizes(&merged(&[&["a", "b"], &[], &["twelve bytes"]])).is_empty());
    }

    #[test]
    fn blocks_do_not_get_too_large() {
        let size = Texts::BLOCK_BYTES;
        let [half, rest, larger] =
            [("a", size / 2), ("b", size / 2), ("c", size + 1)].map(|(text, n)| text.repeat(n));
        let batches: [&[&str]; 4] = [
            &[&half, &rest],
            &["the first of the next block"],
            &[&larger, "the last text"],
            &[&larger, &half, "the first of the next block"],
        ];
        let column = merged(&batches);
        assert!(column.iter().flatten().eq(batches.concat()));
        assert_eq!(block_sizes(&column), [size, 27, size + 1, 13]);
    }

    #[test]
    fn room_that_there_is_not_does_not_abort() {
        let mut items = with_room::<u128>(usize::MAX);
        items.extend([1, 2]);
        assert_eq!(items, [1, 2]);
    }

    #[test]
    fn types_that_no_column_has_are_an_error() {
        assert!(MergedColumn::new(&DataType::Boolean, 1).is_err());
        assert!(MergedColumn::new(&DataType::Time64(TimeUnit::Nanosecond), 1).is_err());
    }
}
