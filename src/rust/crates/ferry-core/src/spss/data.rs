//! The rows of an SPSS .sav or .zsav file's data.

use crate::ScanOptions;
use crate::error::ReadResult;
use crate::output::{Batches, RowDecoder};
use crate::parallel::{FixedRows, MIN_PARALLEL_ROWS};
use crate::source::ReadSource;
use crate::spss::columns::columns;
use crate::spss::compressed::{self, CompressedRows};
use crate::spss::error::{Error, Result};
use crate::spss::reader::SpssReader;
use crate::spss::types::{Header, Metadata};

/// The rows `opts` asks for of the file `reader` has open.
pub(crate) fn batches(reader: &SpssReader, opts: &ScanOptions) -> ReadResult<Batches> {
    let metadata = reader.metadata();
    let header = reader.header();
    let source = reader.source();
    let row_len = metadata.row_len();
    let decoder = RowDecoder::new(columns(metadata, header.endian, opts)?, row_len);
    let rows = opts.row_range(usize::try_from(metadata.row_count).unwrap_or(usize::MAX));
    let batch_rows = opts.batch_rows(row_len);
    let threads = opts.thread_count();

    if header.compression == 0 {
        let fixed = FixedRows {
            source,
            data_start: metadata.data_start()?,
            decoder,
        };
        return Ok(fixed.batches(rows, batch_rows, threads));
    }
    compressed::batches(reader, decoder, rows, batch_rows, threads)
}

/// The number of rows in the data section, or `limit` if there are at least as
/// many, counted from the data itself by up to `threads` threads: for files whose header doesn't record it (a row count of -1, as written by
/// programs that stream the data). Uncompressed rows have a fixed size; a
/// compressed data section is expanded, without decoding, up to there. An error
/// if it ends inside of a row.
pub(crate) fn count_rows(
    source: &dyn ReadSource,
    metadata: &Metadata,
    header: &Header,
    limit: usize,
    threads: usize,
) -> Result<u64> {
    let record_len = metadata.row_len();
    if record_len == 0 {
        return Ok(0);
    }
    if header.compression == 0 {
        let data_len = source.byte_len()?.saturating_sub(metadata.data_start()?);
        if !data_len.is_multiple_of(record_len as u64) {
            return Err(Error::unexpected_end());
        }
        return Ok((data_len / record_len as u64).min(limit as u64));
    }
    let threads = if limit < MIN_PARALLEL_ROWS {
        1
    } else {
        threads
    };
    let mut rows = CompressedRows::open(source, metadata, header, &[], threads)?;
    let count = rows.skip_rows(limit)?;
    if rows.ended_in_row {
        return Err(Error::unexpected_end());
    }
    Ok(count as u64)
}
