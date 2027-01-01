//! Readers for SAS (`.sas7bdat`, `.sas7bcat`, `.xpt`), Stata (`.dta`) and SPSS
//! (`.sav`, `.zsav`, `.por`) files, which decode their data into Arrow record
//! batches.
//!
//! [`readstat_batches`] reads the data of a file of any of the formats,
//! [`readstat_metadata`] what it says about it.

mod code_pages;
mod diagnostics;
mod distinct;
mod encoding;
mod error;
#[cfg(test)]
mod fixtures;
mod output;
mod parallel;
mod sas;
mod source;
mod spss;
mod stata;
mod text_utils;
mod times;
mod variables;

pub use diagnostics::{Diagnostics, WarningKind, WarningReport};
pub use encoding::TextEncoding;
pub use error::{ErrorKind, ReadError, ReadResult};
pub use output::Batches;
pub use source::{LocalFileSource, ReadSeek, ReadSource};
pub use times::TimeKind;
pub use variables::{Code, VariableMetadata, label_of_field};

use std::ops::Range;
use std::sync::Arc;

/// Default rows per batch for rows of `row_bytes` raw bytes: about 4MB of row data, the
/// range where batches were both fastest and lightest. Very wide rows still get batches
/// of up to ~32MB rather than one or two rows, whose per-column overhead dominates.
/// On one thread, which has only one batch in memory at a time, they are larger.
fn default_batch_rows(row_bytes: usize, threads: usize) -> usize {
    const TARGET_BYTES: usize = 4 << 20;
    let (wide_rows, wide_bytes) = if threads == 1 {
        (4_000, 64 << 20)
    } else {
        (1_000, 32 << 20)
    };
    let row_bytes = row_bytes.max(1);
    let min_rows = (wide_bytes / row_bytes).clamp(1, wide_rows);
    (TARGET_BYTES / row_bytes).clamp(min_rows, 100_000)
}

/// What to read of a file, and how.
#[derive(Clone)]
pub struct ScanOptions {
    /// The columns to read, in this order; all of them if `None` or empty.
    pub columns: Option<Vec<String>>,
    /// Rows to skip at the start.
    pub offset: usize,
    /// Rows to read at most, after those skipped.
    pub n_rows: Option<usize>,
    /// Threads to decode with; by default, one per physical core.
    pub threads: Option<usize>,
    /// Rows per batch.
    pub chunk_size: Option<usize>,
    /// Read empty strings as null, unless they have a label that
    /// `value_labels_as_strings` applies.
    pub missing_string_as_null: bool,
    /// Read labelled columns as the labels of their values.
    pub value_labels_as_strings: bool,
    /// Keep SPSS user-defined missing values as values instead of nulls.
    pub keep_user_missing: bool,
    /// Read dates, datetimes, times and durations as [`TimeKind`] says, instead
    /// of as the numbers the file stores, in its own unit and from its own
    /// epoch.
    pub convert_dates: bool,
    /// Add a column with the special (Stata, SAS) or user-defined (SPSS)
    /// missing values of a column, which read as null in the column itself.
    pub missing_codes: Option<MissingCodeOptions>,
    /// A SAS format catalog (`.sas7bcat`) holding the value labels of SAS
    /// columns, applied when `value_labels_as_strings`.
    pub sas_catalog: Option<Arc<dyn ReadSource>>,
    /// The encoding of the file's text, instead of the one it says it is in,
    /// or its format is in if it doesn't say. Not for `.por` files.
    pub text_encoding: Option<TextEncoding>,
    /// Where the read records the problems it works around (see
    /// [`Diagnostics`]); none are recorded without one.
    pub diagnostics: Option<Arc<Diagnostics>>,
}

/// Which columns get a column of missing codes, and its name.
#[derive(Debug, Clone)]
pub struct MissingCodeOptions {
    /// The columns whose codes to add: every column that can have them if
    /// `None`.
    pub columns: Option<Vec<String>>,
    /// What the name of a column of codes adds to its column's.
    pub suffix: String,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            columns: None,
            offset: 0,
            n_rows: None,
            threads: None,
            chunk_size: None,
            missing_string_as_null: true,
            value_labels_as_strings: true,
            keep_user_missing: false,
            convert_dates: true,
            missing_codes: None,
            sas_catalog: None,
            text_encoding: None,
            diagnostics: None,
        }
    }
}

impl ScanOptions {
    /// The rows to read of a file of `total` rows.
    pub(crate) fn row_range(&self, total: usize) -> Range<usize> {
        let start = self.offset.min(total);
        let rows = self.n_rows.unwrap_or(usize::MAX).min(total - start);
        start..start + rows
    }

    /// Rows per batch, for rows of `row_len` bytes.
    pub(crate) fn batch_rows(&self, row_len: usize) -> usize {
        self.chunk_size
            .unwrap_or_else(|| default_batch_rows(row_len, self.thread_count()))
            .max(1)
    }

    /// The threads a read with these options decodes with.
    pub fn thread_count(&self) -> usize {
        parallel::thread_count(self.threads)
    }
}

/// The format of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadStatFormat {
    Sas,
    SasXpt,
    Stata,
    Spss,
    Por,
}

/// The data of a file, decoded as its batches are asked for.
pub fn readstat_batches(
    source: Arc<dyn ReadSource>,
    format: ReadStatFormat,
    opts: &ScanOptions,
) -> ReadResult<Batches> {
    match format {
        ReadStatFormat::Sas => {
            let mut reader = sas::Sas7bdatReader::open(source, opts.text_encoding)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            let catalog = sas_catalog(&reader, opts)?;
            sas::batches::batches(&reader, catalog.as_ref(), opts)
        }
        ReadStatFormat::SasXpt => sas::xpt::batches(source, opts),
        ReadStatFormat::Stata => {
            let mut reader = stata::StataReader::open(source, opts.text_encoding)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            stata::data::batches(&reader, opts)
        }
        ReadStatFormat::Spss => {
            let mut reader = spss::SpssReader::open(source, opts.text_encoding)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            let end = opts
                .offset
                .saturating_add(opts.n_rows.unwrap_or(usize::MAX));
            reader.count_rows(end, opts.thread_count())?;
            spss::data::batches(&reader, opts)
        }
        ReadStatFormat::Por => spss::por::batches(source.as_ref(), opts),
    }
}

/// The format catalog `opts` gives for the SAS file `reader` has open, if any.
fn sas_catalog(
    reader: &sas::Sas7bdatReader,
    opts: &ScanOptions,
) -> sas::Result<Option<sas::catalog::CatalogMap>> {
    let Some(source) = &opts.sas_catalog else {
        return Ok(None);
    };
    let encoding = reader.metadata().encoding;
    sas::catalog::read_catalog(source.as_ref(), encoding, opts.diagnostics.as_deref())
        .map(Some)
        .map_err(|e| sas::Error::Catalog(Box::new(e)))
}

/// What a file says about its data.
#[derive(Debug, Clone)]
pub struct ReadStatMetadata {
    /// Rows the data has, if the file records it (`.por` and `.xpt` v5 don't).
    pub row_count: Option<u64>,
    /// The dataset's label.
    pub file_label: Option<String>,
    /// The name of the encoding the file's text was read in; `None` if that is a
    /// guess: for a `.por`, and a `.xpt` if none was given.
    pub encoding: Option<String>,
    pub variables: Vec<VariableMetadata>,
}

/// What a file says about its data, read without decoding any.
///
/// Of `opts`, only `sas_catalog` (the value labels of a SAS file, which the
/// data file doesn't hold), `text_encoding` and `diagnostics` apply.
pub fn readstat_metadata(
    source: Arc<dyn ReadSource>,
    format: ReadStatFormat,
    opts: &ScanOptions,
) -> ReadResult<ReadStatMetadata> {
    let non_empty = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_string());
    Ok(match format {
        ReadStatFormat::Sas => {
            let mut reader = sas::Sas7bdatReader::open(source, opts.text_encoding)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            let meta = reader.metadata();
            let mut variables = meta.table.clone();
            if let Some(catalog) = &sas_catalog(&reader, opts)? {
                sas::value_labels::add_catalog_labels(&mut variables, &meta.columns, catalog);
            }
            ReadStatMetadata {
                row_count: Some(meta.row_count as u64),
                file_label: non_empty(&meta.file_label),
                encoding: Some(meta.encoding.name().to_string()),
                variables,
            }
        }
        ReadStatFormat::SasXpt => {
            let meta = sas::xpt::read_xpt_metadata(source.as_ref(), opts.text_encoding)?;
            ReadStatMetadata {
                row_count: meta.row_count.map(|count| count as u64),
                file_label: non_empty(&meta.file_label),
                encoding: opts.text_encoding.map(|e| e.name().to_string()),
                variables: meta.table,
            }
        }
        ReadStatFormat::Stata => {
            let reader = stata::StataReader::open(source, opts.text_encoding)?;
            let meta = reader.metadata();
            ReadStatMetadata {
                row_count: Some(meta.row_count),
                file_label: meta.data_label.as_deref().and_then(non_empty),
                encoding: Some(meta.encoding.name().to_string()),
                variables: reader.variables(),
            }
        }
        ReadStatFormat::Spss => {
            let mut reader = spss::SpssReader::open(source, opts.text_encoding)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            reader.count_rows(usize::MAX, opts.thread_count())?;
            let meta = reader.metadata();
            ReadStatMetadata {
                // Counted from the data when the header doesn't record it.
                row_count: Some(meta.row_count),
                file_label: non_empty(&reader.metadata().file_label),
                encoding: Some(meta.encoding.name().to_string()),
                variables: meta.described_variables(),
            }
        }
        ReadStatFormat::Por => {
            let meta = spss::por::read_por_metadata(source.as_ref())?;
            ReadStatMetadata {
                row_count: None,
                file_label: non_empty(&meta.file_label),
                encoding: None,
                variables: meta.described_variables(),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_ranges_stay_within_the_file() {
        let range = |offset, n_rows| {
            let opts = ScanOptions {
                offset,
                n_rows,
                ..ScanOptions::default()
            };
            opts.row_range(10)
        };
        assert_eq!(range(0, None), 0..10);
        assert_eq!(range(3, Some(4)), 3..7);
        assert_eq!(range(3, Some(100)), 3..10);
        assert_eq!(range(20, Some(4)), 10..10);
        assert_eq!(range(0, Some(0)), 0..0);
    }

    /// A Stata 118 file holding Latin-1 text: all 151 values of its one
    /// column have a byte that isn't valid UTF-8.
    fn latin1_in_utf8_fixture() -> Option<std::path::PathBuf> {
        fixtures::fixture("stata/stata1_encoding_118.dta")
    }

    #[test]
    fn invalid_text_is_counted_once_per_value_however_the_read_is_split() {
        let Some(path) = latin1_in_utf8_fixture() else {
            return;
        };
        for (threads, chunk_size) in [(1, None), (1, Some(7)), (4, Some(7)), (4, Some(50))] {
            let diagnostics = Arc::new(Diagnostics::new());
            let opts = ScanOptions {
                threads: Some(threads),
                chunk_size,
                diagnostics: Some(Arc::clone(&diagnostics)),
                ..ScanOptions::default()
            };
            let source = Arc::new(LocalFileSource::new(&path));
            let batches = readstat_batches(source, ReadStatFormat::Stata, &opts).unwrap();
            let rows: usize = batches.map(|batch| batch.unwrap().num_rows()).sum();
            assert_eq!(rows, 151);
            assert_eq!(
                diagnostics.take(),
                vec![WarningReport {
                    kind: WarningKind::InvalidText {
                        column: 0,
                        name: "kreis1849".to_string(),
                        encoding: "UTF-8",
                    },
                    count: 151,
                    locations: Vec::new(),
                }]
            );
        }
    }
}
