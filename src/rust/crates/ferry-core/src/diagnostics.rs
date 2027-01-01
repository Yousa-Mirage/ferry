//! Warnings about problems a read worked around: the data read may differ
//! from what the file meant to hold.
//!
//! A read collects them in the [`Diagnostics`] it is given
//! ([`crate::ScanOptions::diagnostics`]), from whichever thread decodes the
//! data, and the caller takes them once the read is done
//! ([`Diagnostics::take`]). Without one, nothing is collected.

use crate::encoding::TextEncoding;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

/// The kinds of problems a read warns about, in the order they are reported:
/// the file's first, then its data's. Kinds with fields are reported apart
/// for each value of them, e.g. [`Self::InvalidText`] for each column.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum WarningKind {
    /// The encoding the file says its text is in can't be decoded, so it was
    /// decoded as `decoded_as` instead. A SAS file has the `code` of one of
    /// SAS's encodings, `name` (`None` if it isn't the code of any), an SPSS
    /// file either a `name` or a code page, `code`. The file can also be the SAS
    /// catalog of the one that is read.
    UnsupportedEncoding {
        in_catalog: bool,
        code: Option<i32>,
        name: Option<String>,
        decoded_as: &'static str,
    },
    /// A SAS column's name, format or label, or the file label, points past
    /// the file's column text blocks, and was read from the last one, which is
    /// a guess (ReadStat fails). Counted by text, located by column (1-based;
    /// the file label has none).
    ColumnTextOutOfRange,
    /// Blocks of a SAS format catalog that couldn't be read in full: their
    /// value labels are missing, or some of them. Counted by block.
    UnreadableCatalogBlocks,
    /// A compressed SAS row records a length longer than a row. It was read
    /// up to the end of the row (haven fails), but its values may be wrong. Located by its row in the file (1-based, rows SAS marked
    /// deleted not counted).
    CorruptRowLength,
    /// Values of the column at `column` (0-based, in the file) named `name`
    /// had bytes that aren't valid in `encoding`,
    /// each malformed sequence read as U+FFFD. Counted by value.
    InvalidText {
        column: usize,
        name: String,
        encoding: &'static str,
    },
    /// Values of the column at `column` (0-based, in the file) named `name`
    /// end inside a character of `encoding`, which was left out. Counted by value.
    CutOffText {
        column: usize,
        name: String,
        encoding: &'static str,
    },
    /// Values of the column at `column` (0-based, in the file) named `name`
    /// had a NUL and more text after it, which was left out, as in ReadStat.
    /// Counted by value. Not for Stata and SAS7BDAT files, whose text ends at
    /// a NUL.
    TextAfterNul { column: usize, name: String },
    /// Values of the column at `column` (0-based, in the file) named `name`
    /// are long strings (strLs) stored elsewhere in the Stata file, where they
    /// aren't. They are null. Counted by value.
    MissingLongText { column: usize, name: String },
    /// Dates of the column at `column` (0-based, in the file) named `name`
    /// had a fraction of a day, or of another period they count, which was
    /// left out. Counted by value.
    DateFraction { column: usize, name: String },
}

impl WarningKind {
    /// The kind's name, for callers that report it, e.g. as a condition class.
    pub fn id(&self) -> &'static str {
        match self {
            Self::CorruptRowLength => "corrupt_row_length",
            Self::InvalidText { .. } => "invalid_text",
            Self::CutOffText { .. } => "cut_off_text",
            Self::TextAfterNul { .. } => "text_after_nul",
            Self::MissingLongText { .. } => "missing_long_text",
            Self::DateFraction { .. } => "date_fraction",
            Self::UnsupportedEncoding { .. } => "unsupported_encoding",
            Self::ColumnTextOutOfRange => "column_text_out_of_range",
            Self::UnreadableCatalogBlocks => "unreadable_catalog_blocks",
        }
    }

    /// The kind's fields as `(name, value)` text, for callers that report
    /// them; a column is 1-based here. A field that is `None` is left out.
    pub fn details(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::InvalidText {
                column,
                name,
                encoding,
            }
            | Self::CutOffText {
                column,
                name,
                encoding,
            } => vec![
                ("column", (column + 1).to_string()),
                ("name", name.clone()),
                ("encoding", (*encoding).to_string()),
            ],
            Self::TextAfterNul { column, name }
            | Self::MissingLongText { column, name }
            | Self::DateFraction { column, name } => {
                vec![("column", (column + 1).to_string()), ("name", name.clone())]
            }
            Self::UnsupportedEncoding {
                in_catalog,
                code,
                name,
                decoded_as,
            } => {
                let mut details = Vec::new();
                if *in_catalog {
                    details.push(("in_catalog", "true".to_string()));
                }
                if let Some(code) = code {
                    details.push(("code", code.to_string()));
                }
                if let Some(name) = name {
                    details.push(("name", name.clone()));
                }
                details.push(("decoded_as", (*decoded_as).to_string()));
                details
            }
            Self::CorruptRowLength | Self::ColumnTextOutOfRange | Self::UnreadableCatalogBlocks => {
                Vec::new()
            }
        }
    }
}

/// Each kind of warning a read had: how often, and where first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarningReport {
    pub kind: WarningKind,
    /// How many times it happened.
    pub count: usize,
    /// The first [`Diagnostics::MAX_LOCATIONS`] places it happened, in
    /// increasing order; what a place is depends on the kind.
    pub locations: Vec<usize>,
}

/// The warnings of a read, collected from any thread.
#[derive(Debug, Default)]
pub struct Diagnostics {
    tallies: Mutex<BTreeMap<WarningKind, Tally>>,
}

#[derive(Debug, Default)]
struct Tally {
    count: usize,
    locations: BTreeSet<usize>,
}

impl Diagnostics {
    /// The places kept per kind of warning. Only the first are kept, whatever
    /// order threads report them in, so reports don't depend on threading.
    pub const MAX_LOCATIONS: usize = 5;

    pub fn new() -> Self {
        Self::default()
    }

    /// Record a warning of `kind` at `location`.
    pub fn warn(&self, kind: WarningKind, location: usize) {
        self.record(kind, 1, std::iter::once(location));
    }

    /// Record `count` warnings of `kind` with no location.
    pub fn add(&self, kind: WarningKind, count: usize) {
        if count > 0 {
            self.record(kind, count, std::iter::empty());
        }
    }

    /// Record the warnings of `reports`, e.g. collected before this was
    /// given to a read.
    pub fn merge(&self, reports: Vec<WarningReport>) {
        for report in reports {
            self.record(report.kind, report.count, report.locations);
        }
    }

    fn record(&self, kind: WarningKind, count: usize, locations: impl IntoIterator<Item = usize>) {
        // A thread that panicked while holding the lock left the tallies
        // consistent (each update is a count and inserts), so keep them.
        let mut tallies = self.tallies.lock().unwrap_or_else(PoisonError::into_inner);
        let tally = tallies.entry(kind).or_default();
        tally.count += count;
        for location in locations {
            tally.locations.insert(location);
            if tally.locations.len() > Self::MAX_LOCATIONS {
                tally.locations.pop_last();
            }
        }
    }

    /// The warnings recorded so far, one report per kind in the order of
    /// [`WarningKind`], leaving none.
    pub fn take(&self) -> Vec<WarningReport> {
        let mut tallies = self.tallies.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *tallies)
            .into_iter()
            .map(|(kind, tally)| WarningReport {
                kind,
                count: tally.count,
                locations: tally.locations.into_iter().collect(),
            })
            .collect()
    }
}

/// What is wrong with the text of a cell.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TextFlaws {
    /// It has malformed bytes ([`WarningKind::InvalidText`]).
    pub(crate) invalid: bool,
    /// It ends inside a character ([`WarningKind::CutOffText`]).
    pub(crate) cut_off: bool,
    /// It has a NUL with more text after it ([`WarningKind::TextAfterNul`]).
    pub(crate) after_nul: bool,
}

impl TextFlaws {
    /// Add those of another part of the cell.
    pub(crate) fn add(&mut self, other: Self) {
        self.invalid |= other.invalid;
        self.cut_off |= other.cut_off;
        self.after_nul |= other.after_nul;
    }
}

/// Counts the values of one string column of a batch whose text has flaws or
/// isn't in the file, and reports them when dropped.
#[derive(Debug, Default)]
pub(crate) struct TextTally {
    /// `None` when the read collects no warnings: nothing to report.
    target: Option<(Arc<Diagnostics>, usize, String, &'static str)>,
    invalid: usize,
    cut_off: usize,
    after_nul: usize,
    not_found: usize,
}

impl TextTally {
    /// A tally for the column at `column` (0-based, in the file) named
    /// `name`, decoded as `encoding`, reporting into `diagnostics`.
    pub(crate) fn new(
        diagnostics: Option<&Arc<Diagnostics>>,
        column: usize,
        name: &str,
        encoding: TextEncoding,
    ) -> Self {
        Self {
            target: diagnostics.map(|d| (Arc::clone(d), column, name.to_string(), encoding.name())),
            invalid: 0,
            cut_off: 0,
            after_nul: 0,
            not_found: 0,
        }
    }

    /// Count `values` whose text has these `flaws`.
    #[inline]
    pub(crate) fn record(&mut self, flaws: TextFlaws, values: usize) {
        self.invalid += usize::from(flaws.invalid) * values;
        self.cut_off += usize::from(flaws.cut_off) * values;
        self.after_nul += usize::from(flaws.after_nul) * values;
    }

    /// Count a value whose text isn't in the file.
    pub(crate) fn record_not_found(&mut self) {
        self.not_found += 1;
    }
}

impl Drop for TextTally {
    fn drop(&mut self) {
        if self.invalid + self.cut_off + self.after_nul + self.not_found == 0 {
            return;
        }
        if let Some((diagnostics, column, name, encoding)) = self.target.take() {
            let kind = WarningKind::TextAfterNul {
                column,
                name: name.clone(),
            };
            diagnostics.add(kind, self.after_nul);
            let kind = WarningKind::MissingLongText {
                column,
                name: name.clone(),
            };
            diagnostics.add(kind, self.not_found);
            let kind = WarningKind::CutOffText {
                column,
                name: name.clone(),
                encoding,
            };
            diagnostics.add(kind, self.cut_off);
            let kind = WarningKind::InvalidText {
                column,
                name,
                encoding,
            };
            diagnostics.add(kind, self.invalid);
        }
    }
}

/// Counts the dates of one column of a batch that have a fraction, which is left
/// out ([`WarningKind::DateFraction`]), and reports them when dropped.
#[derive(Debug)]
pub(crate) struct DateTally {
    /// `None` when the read collects no warnings: nothing to report.
    target: Option<(Arc<Diagnostics>, WarningKind)>,
    fractions: usize,
}

impl DateTally {
    /// A tally for the column at `column` (0-based, in the file) named `name`,
    /// reporting into `diagnostics`.
    pub(crate) fn new(diagnostics: Option<&Arc<Diagnostics>>, column: usize, name: &str) -> Self {
        let name = name.to_string();
        Self {
            target: diagnostics
                .map(|d| (Arc::clone(d), WarningKind::DateFraction { column, name })),
            fractions: 0,
        }
    }

    /// Count a date that the file stores as this number of days, or of other
    /// periods.
    #[inline]
    pub(crate) fn record(&mut self, stored: f64) {
        // Not for infinity or NaN.
        self.fractions += usize::from(stored.floor() < stored);
    }
}

impl Drop for DateTally {
    fn drop(&mut self) {
        if let Some((diagnostics, kind)) = self.target.take() {
            diagnostics.add(kind, self.fractions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DateTally, Diagnostics, TextEncoding, TextFlaws, TextTally, WarningKind, WarningReport,
    };
    use std::sync::Arc;

    const GBK: TextEncoding = TextEncoding::web(encoding_rs::GBK);

    #[test]
    fn no_warnings_is_an_empty_report() {
        assert_eq!(Diagnostics::new().take(), Vec::new());
    }

    #[test]
    fn warnings_are_counted_with_their_first_locations_in_order() {
        let diagnostics = Diagnostics::new();
        for location in [9, 3, 7, 1, 8, 2, 5] {
            diagnostics.warn(WarningKind::CorruptRowLength, location);
        }
        assert_eq!(
            diagnostics.take(),
            vec![WarningReport {
                kind: WarningKind::CorruptRowLength,
                count: 7,
                locations: vec![1, 2, 3, 5, 7],
            }]
        );
    }

    #[test]
    fn take_leaves_no_warnings() {
        let diagnostics = Diagnostics::new();
        diagnostics.warn(WarningKind::CorruptRowLength, 1);
        diagnostics.take();
        assert_eq!(diagnostics.take(), Vec::new());
    }

    #[test]
    fn warnings_from_threads_are_all_counted_and_keep_the_first_locations() {
        let diagnostics = Diagnostics::new();
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let diagnostics = &diagnostics;
                scope.spawn(move || {
                    for row in (thread..100).step_by(4) {
                        diagnostics.warn(WarningKind::CorruptRowLength, 100 - row);
                    }
                });
            }
        });
        assert_eq!(
            diagnostics.take(),
            vec![WarningReport {
                kind: WarningKind::CorruptRowLength,
                count: 100,
                locations: vec![1, 2, 3, 4, 5],
            }]
        );
    }

    #[test]
    fn counts_without_locations_add_up() {
        let diagnostics = Diagnostics::new();
        diagnostics.add(WarningKind::UnreadableCatalogBlocks, 2);
        diagnostics.add(WarningKind::UnreadableCatalogBlocks, 0);
        diagnostics.add(WarningKind::UnreadableCatalogBlocks, 3);
        assert_eq!(
            diagnostics.take(),
            vec![WarningReport {
                kind: WarningKind::UnreadableCatalogBlocks,
                count: 5,
                locations: Vec::new(),
            }]
        );
    }

    #[test]
    fn merged_reports_add_to_the_warnings_recorded() {
        let before = Diagnostics::new();
        for location in [4, 6, 8] {
            before.warn(WarningKind::ColumnTextOutOfRange, location);
        }
        let diagnostics = Diagnostics::new();
        for location in [1, 5, 7] {
            diagnostics.warn(WarningKind::ColumnTextOutOfRange, location);
        }
        diagnostics.merge(before.take());
        assert_eq!(
            diagnostics.take(),
            vec![WarningReport {
                kind: WarningKind::ColumnTextOutOfRange,
                count: 6,
                locations: vec![1, 4, 5, 6, 7],
            }]
        );
    }

    #[test]
    fn invalid_text_is_reported_by_column_when_the_tallies_are_dropped() {
        let diagnostics = Arc::new(Diagnostics::new());
        for (column, name, errors) in [
            (3, "b", [true, false, true]),
            (1, "a", [false, true, false]),
        ] {
            let mut tally = TextTally::new(Some(&diagnostics), column, name, GBK);
            for invalid in errors {
                let flaws = TextFlaws {
                    invalid,
                    ..TextFlaws::default()
                };
                tally.record(flaws, 1);
            }
        }
        let mut clean = TextTally::new(Some(&diagnostics), 0, "z", GBK);
        clean.record(TextFlaws::default(), 3);
        drop(clean);
        let report = |column: usize, name: &str, count| WarningReport {
            kind: WarningKind::InvalidText {
                column,
                name: name.to_string(),
                encoding: "GBK",
            },
            count,
            locations: Vec::new(),
        };
        assert_eq!(
            diagnostics.take(),
            vec![report(1, "a", 1), report(3, "b", 2)]
        );
    }
    #[test]
    fn dates_with_a_fraction_are_counted_when_the_tally_is_dropped() {
        let diagnostics = Arc::new(Diagnostics::new());
        let mut tally = DateTally::new(Some(&diagnostics), 2, "d");
        for stored in [0.0, 0.5, -0.5, -3.0, 1e300, f64::INFINITY, f64::NAN] {
            tally.record(stored);
        }
        drop(tally);
        drop(DateTally::new(Some(&diagnostics), 1, "whole"));
        assert_eq!(
            diagnostics.take(),
            vec![WarningReport {
                kind: WarningKind::DateFraction {
                    column: 2,
                    name: "d".to_string(),
                },
                count: 2,
                locations: Vec::new(),
            }]
        );
    }
}
