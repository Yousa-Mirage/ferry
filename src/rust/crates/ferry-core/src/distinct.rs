//! The text of a column's cells, each text of which is kept once.

use ahash::RandomState;
use arrow_array::builder::{ArrayBuilder, StringViewBuilder};
use arrow_array::{Array, ArrayRef, DictionaryArray, UInt32Array};
use hashbrown::HashTable;
use hashbrown::hash_table::Entry;
use std::ops::Range;
use std::sync::Arc;

/// Collects the text of the cells of a batch as a dictionary. Few columns have
/// a text of its own in most cells, and to compare the bytes of one with those
/// seen before is much faster than to decode, copy and later make an R string
/// of it again.
pub(crate) struct DistinctTexts {
    /// The code of each cell: where in `texts` its text is.
    codes: Vec<u32>,
    texts: StringViewBuilder,
    /// The code of null, once there is one.
    null: Option<u32>,
    /// The codes of the keys seen, with a part of their hash, as that is
    /// faster to compare. `None` once most cells turned out to have a key of
    /// their own.
    seen: Option<HashTable<(u32, u32)>>,
    hasher: RandomState,
    /// The bytes of the keys, one after another, and where that of each code
    /// is.
    keys: Vec<u8>,
    key_ranges: Vec<Range<usize>>,
}

impl DistinctTexts {
    /// Cells to look at before giving up on finding the same text again.
    const MIN_CELLS: usize = 2000;

    /// For about `cells` cells.
    pub(crate) fn new(cells: usize) -> Self {
        Self {
            codes: Vec::with_capacity(cells),
            texts: StringViewBuilder::new(),
            null: None,
            seen: Some(HashTable::new()),
            hasher: RandomState::with_seeds(1, 2, 3, 4),
            keys: Vec::new(),
            key_ranges: Vec::new(),
        }
    }

    /// Add a cell. Cells with the same `key` have the same text, which `write`
    /// appends, or null: it is only called if the key is new, and gets the
    /// code of the text too.
    #[inline]
    pub(crate) fn push(&mut self, key: &[u8], write: impl FnOnce(u32, &mut StringViewBuilder)) {
        let next = self.texts.len() as u32;
        let code = match self.known_code(key, next) {
            Some(code) => code,
            None => {
                write(next, &mut self.texts);
                next
            }
        };
        self.codes.push(code);
    }

    /// Add a cell without text.
    pub(crate) fn push_null(&mut self) {
        let code = *self.null.get_or_insert_with(|| {
            let code = self.texts.len() as u32;
            self.texts.append_null();
            // So that there is a range for every code.
            self.key_ranges.push(0..0);
            code
        });
        self.codes.push(code);
    }

    /// The code of `key`, unless it is new, and gets the code `next`.
    #[inline]
    fn known_code(&mut self, key: &[u8], next: u32) -> Option<u32> {
        let Self {
            seen,
            hasher,
            keys,
            key_ranges,
            ..
        } = self;
        let seen = seen.as_mut()?;
        let key_of = |code: u32| &keys[key_ranges[code as usize].clone()];
        let hash = hasher.hash_one(key);
        let entry = seen.entry(
            hash,
            |&(part, code)| part == hash as u32 && key_of(code) == key,
            |&(_, code)| hasher.hash_one(key_of(code)),
        );
        match entry {
            Entry::Occupied(entry) => return Some(entry.get().1),
            Entry::Vacant(entry) => entry.insert((hash as u32, next)),
        };
        let start = keys.len();
        keys.extend_from_slice(key);
        key_ranges.push(start..keys.len());
        // Checked now and then only, here where there are more and more keys.
        let cells = self.codes.len();
        if cells >= Self::MIN_CELLS && key_ranges.len() > cells / 10 * 9 {
            self.seen = None;
        }
        None
    }

    /// How many cells have the text of each code.
    pub(crate) fn cells_per_code(&self) -> Vec<usize> {
        let mut cells = vec![0; self.texts.len()];
        for &code in &self.codes {
            cells[code as usize] += 1;
        }
        cells
    }

    /// The cells as a dictionary: those without text are null in its keys.
    pub(crate) fn finish(mut self) -> ArrayRef {
        let texts = self.texts.finish();
        let nulls = texts.nulls().map(|valid| {
            let codes = self.codes.iter();
            codes
                .map(|&code| valid.is_valid(code as usize))
                .collect::<Vec<bool>>()
                .into()
        });
        let keys = UInt32Array::new(self.codes.into(), nulls);
        Arc::new(DictionaryArray::new(keys, Arc::new(texts)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow_array::cast::AsArray;
    use arrow_array::types::UInt32Type;

    /// The text of each of `cells`, which is itself, null if it is empty or
    /// there is none, and how many were written.
    fn collected(cells: &[Option<&str>]) -> (Vec<Option<String>>, usize) {
        let mut texts = DistinctTexts::new(cells.len());
        let mut written = 0;
        for cell in cells {
            let Some(cell) = cell else {
                texts.push_null();
                continue;
            };
            texts.push(cell.as_bytes(), |_, out| {
                written += 1;
                out.append_option((!cell.is_empty()).then_some(cell));
            });
        }
        let column = texts.finish();
        let column = column.as_dictionary::<UInt32Type>();
        let texts = column.values().as_string_view();
        let found = column.keys().iter().map(|code| {
            let code = code? as usize;
            assert!(texts.is_valid(code));
            Some(texts.value(code).to_string())
        });
        (found.collect(), written)
    }

    fn expected(cells: &[Option<&str>]) -> Vec<Option<String>> {
        let cells = cells
            .iter()
            .map(|cell| cell.filter(|cell| !cell.is_empty()));
        cells.map(|cell| cell.map(str::to_string)).collect()
    }

    #[test]
    fn each_text_is_written_once() {
        let long = "longer than what a view holds itself";
        let cells = [
            Some("b"),
            None,
            Some(""),
            Some(long),
            Some("b"),
            None,
            Some(""),
            Some(long),
            Some("bb"),
        ];
        let (texts, written) = collected(&cells);
        assert_eq!(texts, expected(&cells));
        assert_eq!(written, 4);
    }

    #[test]
    fn many_texts_are_told_apart() {
        let cells: Vec<String> = (0..20_000).map(|i| (i % 1500).to_string()).collect();
        let cells: Vec<Option<&str>> = cells.iter().map(|cell| Some(cell.as_str())).collect();
        let (texts, written) = collected(&cells);
        assert_eq!(texts, expected(&cells));
        assert_eq!(written, 1500);
    }

    #[test]
    fn cells_are_right_after_most_had_a_text_of_their_own() {
        let cells: Vec<String> = (0..9000).map(|i| (i % 6000).to_string()).collect();
        let mut cells: Vec<Option<&str>> = cells.iter().map(|cell| Some(cell.as_str())).collect();
        cells.extend([None, Some(""), Some("7"), None]);
        let (texts, written) = collected(&cells);
        assert_eq!(texts, expected(&cells));
        assert_eq!(written, 9002);
    }

    #[test]
    fn the_cells_of_each_text_are_counted() {
        let mut texts = DistinctTexts::new(0);
        for cell in ["a", "b", "a", "a"] {
            texts.push(cell.as_bytes(), |_, out| out.append_value(cell));
        }
        texts.push_null();
        assert_eq!(texts.cells_per_code(), [3, 1, 1]);
    }
}
