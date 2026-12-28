//! Opening a file's data for a read.

use std::sync::Arc;

use ferry_core::{
    Batches, Diagnostics, LocalFileSource, ReadStatFormat, readstat_batches_from_source,
};

use crate::error::ResultExt;
use crate::interrupts::{InterruptibleFile, Interrupts};
use crate::options::ReadOptions;

/// The batches of `path`: the selected columns, in the requested order, each
/// followed by its column of missing codes if it has one, and the threads to
/// read them with. The read records its warnings in `diagnostics`, and ends after
/// one of `interrupts`.
pub fn read_batches(
    path: &str,
    format: ReadStatFormat,
    opts: &ReadOptions,
    diagnostics: Arc<Diagnostics>,
    interrupts: &Arc<Interrupts>,
) -> savvy::Result<(Batches, usize)> {
    let scan = opts.scan_options(diagnostics)?;
    let file = InterruptibleFile {
        file: LocalFileSource::new(path),
        interrupts: Arc::clone(interrupts),
    };
    let batches = readstat_batches_from_source(Arc::new(file), format, &scan).r_err()?;
    Ok((batches, scan.thread_count()))
}
