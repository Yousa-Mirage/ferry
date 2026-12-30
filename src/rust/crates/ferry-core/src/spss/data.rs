//! The rows of an SPSS .sav or .zsav file's data.

use crate::ScanOptions;
use crate::error::ReadResult;
use crate::output::{Batches, RowDecoder};
use crate::parallel::FixedRows;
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

/// The number of rows in the data section, counted from the data itself: for
/// files whose header doesn't record it (a row count of -1, as written by
/// programs that stream the data). Uncompressed rows have a fixed size; a
/// compressed data section is expanded, without decoding, to its end. An error
/// if that isn't the end of a row.
pub(crate) fn count_rows(
    source: &dyn ReadSource,
    metadata: &Metadata,
    header: &Header,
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
        return Ok(data_len / record_len as u64);
    }
    let mut rows = CompressedRows::open(source, metadata, header, 1)?;
    let mut scratch = Vec::new();
    let mut count = 0u64;
    loop {
        scratch.clear();
        let n = rows.read_rows(&mut scratch, 4096)?;
        if rows.ended_in_row {
            return Err(Error::unexpected_end());
        }
        if n == 0 {
            return Ok(count);
        }
        count += n as u64;
    }
}
