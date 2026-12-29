//! The rows of an SPSS .sav or .zsav file's data.

use crate::output::{Batches, ReadResult, RowDecoder};
use crate::parallel::FixedRows;
use crate::source::ReadSource;
use crate::spss::columns::columns;
use crate::spss::compressed::{self, CompressedRows};
use crate::spss::error::{Error, Result};
use crate::spss::reader::SpssReader;
use crate::spss::types::{Header, Metadata};
use crate::ScanOptions;
use std::io::ErrorKind;

/// The rows `opts` asks for of the file `reader` has open.
pub(crate) fn batches(reader: &SpssReader, opts: &ScanOptions) -> ReadResult<Batches> {
    let metadata = reader.metadata();
    let header = reader.header();
    let source = reader.source();
    let row_len = row_len(metadata);
    let decoder = RowDecoder::new(columns(metadata, header.endian, opts)?, row_len);
    let rows = opts.row_range(usize::try_from(metadata.row_count).unwrap_or(usize::MAX));
    let batch_rows = opts.batch_rows(row_len);
    let threads = opts.thread_count();

    if header.compression == 0 {
        let fixed = FixedRows {
            source,
            data_start: data_start(metadata)?,
            decoder,
        };
        return Ok(fixed.batches(rows, batch_rows, threads));
    }
    compressed::batches(reader, decoder, rows, batch_rows, threads)
}

/// Bytes of a row, uncompressed.
pub(crate) fn row_len(metadata: &Metadata) -> usize {
    metadata.variables.iter().map(|v| v.width * 8).sum()
}

pub(crate) fn data_start(metadata: &Metadata) -> Result<u64> {
    metadata
        .data_offset
        .ok_or_else(|| Error::Parse("missing data offset".to_string()))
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
    let record_len = row_len(metadata);
    if record_len == 0 {
        return Ok(0);
    }
    if header.compression == 0 {
        let data_len = source.byte_len()?.saturating_sub(data_start(metadata)?);
        if !data_len.is_multiple_of(record_len as u64) {
            return Err(unexpected_end());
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
            return Err(unexpected_end());
        }
        if n == 0 {
            return Ok(count);
        }
        count += n as u64;
    }
}

/// The error of a file that was cut off.
pub(crate) fn unexpected_end() -> Error {
    Error::Io(std::io::Error::new(
        ErrorKind::UnexpectedEof,
        "failed to fill whole buffer",
    ))
}
