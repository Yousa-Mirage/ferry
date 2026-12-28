//! Readers for SAS (`.sas7bdat`, `.sas7bcat`, `.xpt`), Stata (`.dta`) and SPSS
//! (`.sav`, `.zsav`, `.por`) files, which decode their data into Arrow record
//! batches.
//!
//! [`readstat_batches`] reads the data of a file of any of the formats,
//! [`readstat_metadata`] what it says about it.

pub mod diagnostics;
pub(crate) mod output;
pub(crate) mod parallel;
pub mod sas;
pub mod source;
pub mod spss;
pub mod stata;
pub(crate) mod text_utils;
pub mod times;
pub mod variables;

pub use diagnostics::{Diagnostics, WarningKind, WarningReport};
pub use output::{Batches, ReadError, ReadResult};
pub use source::{InMemorySource, LocalFileSource, ReadSeek, ReadSource};
pub use times::TimeKind;
pub use variables::{label_of_field, VariableMetadata};

pub(crate) use sas::buffer;
pub(crate) use sas::constants;
pub(crate) use sas::data;
pub(crate) use sas::decompressor;
pub(crate) use sas::encoding;
pub(crate) use sas::error;
pub(crate) use sas::header;
pub(crate) use sas::page;
pub(crate) use sas::types;
pub use sas::{Compression, Endian, Error, Format, Result, Sas7bdatReader};

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Default rows per batch for rows of `row_bytes` raw bytes: about 4MB of row data, the
/// range where batches were both fastest and lightest. Very wide rows still get batches
/// of up to ~32MB rather than one or two rows, whose per-column overhead dominates.
fn default_batch_rows(row_bytes: usize) -> usize {
    const TARGET_BYTES: usize = 4 << 20;
    const MAX_BYTES: usize = 32 << 20;
    let row_bytes = row_bytes.max(1);
    let min_rows = (MAX_BYTES / row_bytes).clamp(1, 1_000);
    (TARGET_BYTES / row_bytes).clamp(min_rows, 100_000)
}

/// What to read of a file, and how.
#[derive(Debug, Clone)]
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
    /// Read empty strings as null.
    pub missing_string_as_null: bool,
    /// Read labelled columns as the labels of their values.
    pub value_labels_as_strings: bool,
    /// Keep SPSS user-defined missing values as values instead of nulls.
    pub keep_user_missing: bool,
    /// Add a column with the special (Stata, SAS) or user-defined (SPSS)
    /// missing values of a column, which read as null in the column itself.
    pub missing_codes: Option<MissingCodeOptions>,
    /// The path of a SAS format catalog (`.sas7bcat`) holding the value
    /// labels of SAS columns, applied when `value_labels_as_strings`.
    pub sas_catalog: Option<PathBuf>,
    /// The text encoding of Stata files, instead of the format's default
    /// (UTF-8 from format 118, else Windows-1252, as formats before 118
    /// don't record theirs).
    pub stata_encoding: Option<&'static encoding_rs::Encoding>,
    /// Where the read records the problems it works around (see
    /// [`diagnostics`]); none are recorded without one.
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
            missing_codes: None,
            sas_catalog: None,
            stata_encoding: None,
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
            .unwrap_or_else(|| default_batch_rows(row_len))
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
    path: impl AsRef<Path>,
    format: ReadStatFormat,
    opts: &ScanOptions,
) -> ReadResult<Batches> {
    readstat_batches_from_source(Arc::new(LocalFileSource::new(path)), format, opts)
}

/// [`readstat_batches`] of any [`ReadSource`].
pub fn readstat_batches_from_source(
    source: Arc<dyn ReadSource>,
    format: ReadStatFormat,
    opts: &ScanOptions,
) -> ReadResult<Batches> {
    match format {
        ReadStatFormat::Sas => {
            let mut reader = Sas7bdatReader::open_source(source)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            let catalog = sas_catalog(&reader, opts)?;
            sas::batches::batches(&reader, catalog.as_ref(), opts)
        }
        ReadStatFormat::SasXpt => sas::xpt::batches(source, opts),
        ReadStatFormat::Stata => {
            let mut reader =
                stata::StataReader::open_source_with_encoding(source, opts.stata_encoding)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            stata::data::batches(&reader, opts)
        }
        ReadStatFormat::Spss => {
            let mut reader = spss::SpssReader::open_source(source)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            spss::data::batches(&reader, opts)
        }
        ReadStatFormat::Por => spss::por::batches(source.as_ref(), opts),
    }
}

/// The format catalog `opts` gives for the SAS file `reader` has open, if any.
fn sas_catalog(
    reader: &Sas7bdatReader,
    opts: &ScanOptions,
) -> Result<Option<sas::catalog::CatalogMap>> {
    let Some(path) = &opts.sas_catalog else {
        return Ok(None);
    };
    let source = LocalFileSource::new(path);
    let encoding = reader.metadata().encoding_byte;
    sas::catalog::read_catalog(&source, encoding, opts.diagnostics.as_deref())
        .map(Some)
        .map_err(|e| Error::Catalog(Box::new(e)))
}

/// What a file says about its data.
#[derive(Debug, Clone)]
pub struct ReadStatMetadata {
    /// Rows the data has, if the file records it (`.por` and `.xpt` v5 don't).
    pub row_count: Option<u64>,
    /// The dataset's label.
    pub file_label: Option<String>,
    /// The character encoding of the file's text, if it records one.
    pub encoding: Option<String>,
    pub variables: Vec<VariableMetadata>,
}

/// What a file says about its data, read without decoding any.
///
/// Of `opts`, only `sas_catalog` (the value labels of a SAS file, which the
/// data file doesn't hold), `stata_encoding` and `diagnostics` apply.
pub fn readstat_metadata(
    path: impl AsRef<Path>,
    format: ReadStatFormat,
    opts: &ScanOptions,
) -> ReadResult<ReadStatMetadata> {
    let source = Arc::new(LocalFileSource::new(path));
    let non_empty = |s: &str| (!s.trim().is_empty()).then(|| s.trim().to_string());
    Ok(match format {
        ReadStatFormat::Sas => {
            let mut reader = Sas7bdatReader::open_source(source)?;
            if let Some(diagnostics) = &opts.diagnostics {
                reader.set_diagnostics(Arc::clone(diagnostics));
            }
            let meta = reader.metadata();
            let mut variables = meta.table.clone();
            if let Some(catalog) = &sas_catalog(&reader, opts)? {
                for (variable, column) in variables.iter_mut().zip(&meta.columns) {
                    variable.value_labels = sas::value_labels::catalog_labels(catalog, column);
                }
            }
            ReadStatMetadata {
                row_count: Some(meta.row_count as u64),
                file_label: non_empty(&meta.file_label),
                encoding: Some(encoding::get_encoding_name(meta.encoding_byte).to_string()),
                variables,
            }
        }
        ReadStatFormat::SasXpt => {
            let meta = sas::read_xpt_metadata(source.as_ref())?;
            ReadStatMetadata {
                row_count: meta.row_count.map(|count| count as u64),
                file_label: non_empty(&meta.file_label),
                encoding: None,
                variables: meta.table,
            }
        }
        ReadStatFormat::Stata => {
            let reader =
                stata::StataReader::open_source_with_encoding(source, opts.stata_encoding)?;
            let meta = reader.metadata();
            ReadStatMetadata {
                row_count: Some(meta.row_count),
                file_label: meta.data_label.as_deref().and_then(non_empty),
                encoding: Some(meta.encoding.name().to_string()),
                variables: reader.variables(),
            }
        }
        ReadStatFormat::Spss => {
            let reader = spss::SpssReader::open_source(source)?;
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
                variables: meta.table,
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
    /// column have a byte that isn't valid UTF-8. In the R package's fixtures
    /// (gitignored): None when they haven't been downloaded.
    fn latin1_in_utf8_fixture() -> Option<std::path::PathBuf> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../tests/testthat/fixtures/stata/stata1_encoding_118.dta");
        path.exists().then_some(path)
    }

    #[test]
    fn invalid_text_is_counted_once_per_value_however_the_read_is_split() {
        let Some(path) = latin1_in_utf8_fixture() else {
            eprintln!("skipping: the fixtures haven't been downloaded");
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
            let batches = readstat_batches(&path, ReadStatFormat::Stata, &opts).unwrap();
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
