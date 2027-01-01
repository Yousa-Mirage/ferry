mod arrow;
mod columns;
mod error;
mod interrupts;
mod merge;
mod metadata;
mod options;
mod panics;
mod read;
mod warnings;

use std::sync::Arc;

use ferry_core::Diagnostics;
use savvy::{ListSexp, NotAvailableValue, OwnedStringSexp, StringSexp, savvy};

use crate::interrupts::Interrupts;

/// Read the data of a SAS/Stata/SPSS file.
///
/// `options` is the named list of read options built by `read_impl()`. Returns
/// a list: `columns`, a named list with a vector each, and `n_rows`; or only
/// `failure` if the read failed (see `abort_read()`). The read its
/// warnings in `warnings`, which R creates first so that it has them even then.
/// @noRd
#[savvy]
fn readstat_columns(
    path: &str,
    format: &str,
    options: ListSexp,
    warnings: &ReadWarnings,
) -> savvy::Result<savvy::Sexp> {
    error::or_failure(panics::as_failures(|| {
        let format = options::parse_format(format)?;
        let options = options::ReadOptions::try_from(options)?;
        let diagnostics = warnings.diagnostics.clone();
        let interrupts = Arc::new(Interrupts::new());
        let columns = read::read_batches(path, format, &options, diagnostics, &interrupts)
            .and_then(|(batches, threads)| columns::read_columns(batches, threads, &interrupts));
        interrupts.or(columns)
    }))
}

/// Read the data of a SAS/Stata/SPSS file into an Arrow stream.
///
/// `stream` is the address of an empty `ArrowArrayStream`, which nanoarrow
/// allocated, and `names` what to call the columns, or `NULL`; the others are
/// those of `readstat_columns()`. Returns a list of `lost`, how many times of
/// each column became null as Arrow doesn't have them; or only `failure`, as
/// `readstat_columns()`.
/// @noRd
#[savvy]
fn readstat_stream(
    path: &str,
    format: &str,
    options: ListSexp,
    stream: &str,
    warnings: &ReadWarnings,
    names: Option<StringSexp>,
) -> savvy::Result<savvy::Sexp> {
    error::or_failure(panics::as_failures(|| {
        let format = options::parse_format(format)?;
        let options = options::ReadOptions::try_from(options)?;
        let names: Option<Vec<String>> =
            names.map(|names| names.iter().map(String::from).collect());
        let diagnostics = warnings.diagnostics.clone();
        let interrupts = Arc::new(Interrupts::new());
        let lost = read::read_batches(path, format, &options, diagnostics, &interrupts).and_then(
            |(batches, threads)| {
                arrow::export_stream(batches, threads, names.as_deref(), stream, &interrupts)
            },
        );
        interrupts.or(lost)
    }))
}

/// The warnings of a read, recorded while its data is decoded.
/// @noRd
#[savvy]
struct ReadWarnings {
    diagnostics: Arc<Diagnostics>,
}

#[savvy]
impl ReadWarnings {
    fn new() -> savvy::Result<Self> {
        Ok(Self {
            diagnostics: Arc::new(Diagnostics::new()),
        })
    }

    /// The warnings recorded so far, leaving none: a list of columns `id`,
    /// `count` and `locations`, a warning kind per element.
    fn take(&self) -> savvy::Result<savvy::Sexp> {
        warnings::reports_list(&self.diagnostics.take())
    }
}

/// Read a file's metadata without decoding its data.
///
/// `catalog_file` is a SAS format catalog with the value labels, or `NULL`;
/// `encoding` the encoding of its text if not the one it says, or `NULL`.
/// Returns a named list: the file-level fields, the variables table as a list of columns, and
/// the value labels and SPSS missing values as named lists keyed by variable; or
/// only `failure`, as `readstat_columns()`.
/// The warnings are recorded in `warnings`, as by `readstat_columns()`.
/// @noRd
#[savvy]
fn readstat_metadata(
    path: &str,
    format: &str,
    warnings: &ReadWarnings,
    catalog_file: Option<&str>,
    encoding: Option<&str>,
) -> savvy::Result<savvy::Sexp> {
    error::or_failure(panics::as_failures(|| {
        let format = options::parse_format(format)?;
        let diagnostics = warnings.diagnostics.clone();
        let interrupts = Arc::new(Interrupts::new());
        let meta = metadata::read_metadata(
            path,
            format,
            catalog_file,
            encoding,
            diagnostics,
            &interrupts,
        );
        Ok(metadata::metadata_list(&interrupts.or(meta)?)?)
    }))
}

/// The canonical name of the encoding `label` names (e.g. `"ISO-8859-1"`
/// for `"latin1"`), or `NA` if it names none text can be read in.
/// @noRd
#[savvy]
fn readstat_encoding_name(label: &str) -> savvy::Result<savvy::Sexp> {
    let name = options::encoding_for_label(label).map_or(<&str>::na(), |e| e.name());
    OwnedStringSexp::try_from_scalar(name)?.into()
}
