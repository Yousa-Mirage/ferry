//! Opening a file's data for a read.

use std::sync::Arc;

use ferry_core::{Batches, Diagnostics, ReadStatFormat, readstat_batches};

use crate::error::ResultExt;
use crate::options::ReadOptions;

/// The batches of `path`: the selected columns, in the requested order, each
/// followed by its column of missing codes if it has one, and the threads to
/// read them with. The read records its warnings in `diagnostics`.
pub fn read_batches(
    path: &str,
    format: ReadStatFormat,
    opts: &ReadOptions,
    diagnostics: Arc<Diagnostics>,
) -> savvy::Result<(Batches, usize)> {
    let scan = opts.scan_options(diagnostics)?;
    let batches = readstat_batches(path, format, &scan).r_err()?;
    Ok((batches, scan.thread_count()))
}
