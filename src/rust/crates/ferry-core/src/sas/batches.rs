//! Reads the rows of a SAS7BDAT file in batches, in parallel where the file's
//! layout allows it.

use crate::output::{BatchBuilder, BatchIter, Batches, ReadError, ReadResult, RowDecoder};
use crate::parallel::{job_batches, BatchJob};
use crate::sas::catalog::CatalogMap;
use crate::sas::columns::columns;
use crate::sas::data::DataReader;
use crate::sas::page::PageReader;
use crate::sas::reader::{data_reader_at_page_range, Sas7bdatReader};
use crate::sas::types::{Compression, Endian, Format, Header, Metadata};
use crate::source::{plausible_rows, ReadSeek, ReadSource, MAX_COMPRESSION};
use crate::ScanOptions;
use arrow_array::RecordBatch;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::sync::Arc;

type RowReader = DataReader<BufReader<Box<dyn ReadSeek>>>;

/// The rows `opts` asks for of the file `reader` has open, labelled with
/// `catalog` if `opts` asks for value labels, checked against
/// the row count its header records: a file that yields fewer rows (truncated,
/// or rows the reader could not find) or more is an error, never a silently
/// different result.
pub(crate) fn batches(
    reader: &Sas7bdatReader,
    catalog: Option<&CatalogMap>,
    opts: &ScanOptions,
) -> ReadResult<Batches> {
    let metadata = reader.metadata();
    let row_len = metadata.row_length;
    let decoder = RowDecoder::new(columns(metadata, reader.endian(), catalog, opts)?, row_len);
    let schema = decoder.schema();
    let rows = opts.row_range(metadata.row_count);
    // A dataset without variables has no rows, whatever its header's count.
    if rows.is_empty() || row_len == 0 {
        return Ok(Batches::empty(schema));
    }

    let ratio = match metadata.compression {
        Compression::None => 1,
        _ => MAX_COMPRESSION,
    };
    let file_len = reader.source().byte_len()?;
    let row_count = plausible_rows(rows.len(), row_len, file_len, ratio);
    let batch_rows = opts.batch_rows(row_len);
    // No more threads than batches in the file, or in the rows if read alone.
    let (header_rows, end) = (metadata.row_count, rows.end);
    let threads = opts.thread_count().min(header_rows.div_ceil(batch_rows));
    let scan = Scan {
        reader,
        source: reader.source(),
        metadata: Arc::new(metadata.clone()),
        decoder: Arc::new(decoder),
        batch_rows,
    };
    let checked = |inner: BatchIter, expected: usize| RowCountChecked {
        inner,
        expected,
        seen: 0,
        done: false,
        header_rows,
    };

    // Pages hold varying numbers of rows, so nothing says where row `start`
    // is: a parallel read starts at the first row and drops those before it.
    // That is only worth it if it keeps most of what it reads.
    if threads <= 1 || rows.len() < rows.start {
        let expected = rows.len();
        let batches = scan.serial(rows)?;
        let batches = checked(Box::new(batches), expected);
        return Ok(Batches::new(schema, row_count, batches));
    }
    let from_first = checked(scan.parallel(end, threads)?, end);
    if rows.start == 0 {
        return Ok(Batches::new(schema, row_count, from_first));
    }
    let sliced = Sliced {
        inner: Box::new(from_first),
        skip: rows.start,
        remaining: rows.len(),
    };
    Ok(Batches::new(schema, row_count, sliced))
}

/// A read of a file's rows.
struct Scan<'a> {
    reader: &'a Sas7bdatReader,
    source: Arc<dyn ReadSource>,
    metadata: Arc<Metadata>,
    decoder: Arc<RowDecoder>,
    batch_rows: usize,
}

impl Scan<'_> {
    /// The rows `rows`, read one after another.
    fn serial(&self, rows: Range<usize>) -> ReadResult<SerialBatches> {
        let Self { reader, .. } = self;
        let header = reader.header().clone();
        let mut file = BufReader::new(self.source.open_reader()?);
        file.seek(SeekFrom::Start(header.header_length as u64))?;
        let pages = PageReader::new(file, header, reader.endian(), reader.format());
        let mut data = DataReader::new(
            pages,
            self.metadata.as_ref().clone(),
            reader.initial_data_subheaders().to_vec(),
        )?;
        if rows.start > 0 {
            data.skip_rows(rows.start)?;
        }
        Ok(SerialBatches {
            data,
            decoder: Arc::clone(&self.decoder),
            batch_rows: self.batch_rows,
            remaining: rows.len(),
            block: Vec::new(),
        })
    }

    /// The first `end` rows: those on MIX pages, which come first, read one
    /// after another, then those on the pages after them, a range of pages per
    /// job. Each page's place in the file is known whatever its type, and each
    /// row is uncompressed on its own, so jobs share nothing.
    fn parallel(&self, end: usize, threads: usize) -> ReadResult<BatchIter> {
        let Self {
            reader, batch_rows, ..
        } = self;
        let (header, metadata) = (reader.header(), &self.metadata);
        let mix_rows = reader.mix_data_rows().min(end);
        let on_mix_pages: BatchIter = if mix_rows > 0 {
            Box::new(self.serial(0..mix_rows)?)
        } else {
            Box::new(std::iter::empty())
        };

        let data_len = self
            .source
            .byte_len()?
            .saturating_sub(header.header_length as u64);
        let total_pages = (data_len / header.page_length as u64) as usize;
        let first_page = reader.first_data_page();
        let pages = total_pages.saturating_sub(first_page);
        let remaining = end - mix_rows;
        if pages == 0 || remaining == 0 {
            return Ok(on_mix_pages);
        }

        // Jobs of about a batch each.
        let page_rows = estimate_page_rows(
            self.source.as_ref(),
            header,
            reader.endian(),
            reader.format(),
            first_page,
            metadata.row_count.saturating_sub(reader.mix_data_rows()),
            pages,
        );
        let job_pages = (batch_rows / page_rows).max(1);
        let job = PageJob {
            source: Arc::clone(&self.source),
            header: header.clone(),
            metadata: Arc::clone(metadata),
            endian: reader.endian(),
            format: reader.format(),
            decoder: Arc::clone(&self.decoder),
            batch_rows: *batch_rows,
        };
        let job: Arc<BatchJob> = Arc::new(move |i| {
            let start = first_page + i * job_pages;
            job.run(start, job_pages.min(total_pages - start))
        });
        let n_jobs = pages.div_ceil(job_pages);

        let whole_file = end == metadata.row_count;
        let threads = if whole_file {
            threads
        } else {
            // The jobs are started as rows are asked for: no more at once than
            // it takes to get to `end`, so a few rows don't start them all.
            threads.min(remaining.div_ceil(page_rows * job_pages) + 1)
        };
        let on_data_pages = job_batches(n_jobs, threads, job);
        // The pages of a compressed file can hold more rows than the file has.
        if whole_file && metadata.compression == Compression::None {
            return Ok(Box::new(on_mix_pages.chain(on_data_pages)));
        }
        Ok(Box::new(on_mix_pages.chain(Sliced {
            inner: on_data_pages,
            skip: 0,
            remaining,
        })))
    }
}

/// Decode the next `rows` rows of `data`, fewer at its end: `None` if there
/// are none. `block` is a buffer reused between calls.
fn next_batch(
    data: &mut RowReader,
    decoder: &RowDecoder,
    rows: usize,
    block: &mut Vec<u8>,
) -> ReadResult<Option<RecordBatch>> {
    let block_rows = (BatchBuilder::BLOCK_BYTES / decoder.row_len()).max(1);
    let mut batch: Option<BatchBuilder> = None;
    let mut remaining = rows;
    while remaining > 0 {
        block.clear();
        let n = data.read_rows_bulk(block_rows.min(remaining), block)?;
        if n == 0 {
            break;
        }
        batch
            .get_or_insert_with(|| decoder.batch(rows))
            .push(block)?;
        remaining -= n;
    }
    batch.map(BatchBuilder::finish).transpose()
}

struct SerialBatches {
    data: RowReader,
    decoder: Arc<RowDecoder>,
    batch_rows: usize,
    remaining: usize,
    block: Vec<u8>,
}

impl Iterator for SerialBatches {
    type Item = ReadResult<RecordBatch>;

    fn next(&mut self) -> Option<Self::Item> {
        let rows = self.batch_rows.min(self.remaining);
        let batch = next_batch(&mut self.data, &self.decoder, rows, &mut self.block).transpose()?;
        if let Ok(batch) = &batch {
            self.remaining -= batch.num_rows();
        }
        Some(batch)
    }
}

/// Decodes ranges of a file's pages.
struct PageJob {
    source: Arc<dyn ReadSource>,
    header: Header,
    metadata: Arc<Metadata>,
    endian: Endian,
    format: Format,
    decoder: Arc<RowDecoder>,
    batch_rows: usize,
}

impl PageJob {
    fn run(&self, first_page: usize, pages: usize) -> ReadResult<Vec<RecordBatch>> {
        let mut data = data_reader_at_page_range(
            self.source.as_ref(),
            &self.header,
            &self.metadata,
            self.endian,
            self.format,
            first_page,
            pages,
        )?;
        let mut batches = Vec::new();
        let mut block = Vec::new();
        while let Some(batch) = next_batch(&mut data, &self.decoder, self.batch_rows, &mut block)? {
            batches.push(batch);
        }
        Ok(batches)
    }
}

/// About how many rows a page holds, to size the jobs: what the first data
/// page says, at most the average.
fn estimate_page_rows(
    source: &dyn ReadSource,
    header: &Header,
    endian: Endian,
    format: Format,
    first_page: usize,
    rows: usize,
    pages: usize,
) -> usize {
    let average = rows.div_ceil(pages.max(1)).max(1);
    let count_at = match format {
        Format::Bit64 => 34,
        Format::Bit32 => 18,
    };
    let at = header.header_length as u64 + first_page as u64 * header.page_length as u64 + count_at;
    let read_count = || -> std::io::Result<u16> {
        let mut file = source.open_reader()?;
        file.seek(SeekFrom::Start(at))?;
        let mut count = [0u8; 2];
        file.read_exact(&mut count)?;
        Ok(match endian {
            Endian::Little => u16::from_le_bytes(count),
            Endian::Big => u16::from_be_bytes(count),
        })
    };
    read_count().map_or(average, |count| usize::from(count).clamp(1, average))
}

/// The rows of `inner` after the first `skip`, `remaining` at most.
struct Sliced {
    inner: BatchIter,
    skip: usize,
    remaining: usize,
}

impl Iterator for Sliced {
    type Item = ReadResult<RecordBatch>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.remaining > 0 {
            let batch = match self.inner.next()? {
                Ok(batch) => batch,
                Err(e) => return Some(Err(e)),
            };
            let skipped = self.skip.min(batch.num_rows());
            self.skip -= skipped;
            let rows = (batch.num_rows() - skipped).min(self.remaining);
            if rows > 0 {
                self.remaining -= rows;
                return Some(Ok(batch.slice(skipped, rows)));
            }
        }
        None
    }
}

/// Errors when the batches add up to other than `expected` rows.
struct RowCountChecked {
    inner: BatchIter,
    expected: usize,
    seen: usize,
    done: bool,
    header_rows: usize,
}

impl RowCountChecked {
    fn mismatch(&self, found: &str) -> ReadError {
        ReadError::Message(format!(
            "SAS file: expected {} rows (the header records {} rows), {found}; \
             the file may be truncated or damaged",
            self.expected, self.header_rows
        ))
    }
}

impl Iterator for RowCountChecked {
    type Item = ReadResult<RecordBatch>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        match self.inner.next() {
            Some(Ok(batch)) => {
                self.seen += batch.num_rows();
                if self.seen <= self.expected {
                    return Some(Ok(batch));
                }
                self.done = true;
                Some(Err(self.mismatch("but the file holds more")))
            }
            Some(Err(e)) => {
                self.done = true;
                Some(Err(e))
            }
            None => {
                self.done = true;
                (self.seen < self.expected)
                    .then(|| Err(self.mismatch(&format!("found {}", self.seen))))
            }
        }
    }
}
