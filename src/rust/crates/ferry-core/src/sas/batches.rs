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
use crate::{Diagnostics, ScanOptions, WarningReport};
use arrow_array::RecordBatch;
use std::collections::VecDeque;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::iter::Enumerate;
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
    let (header_rows, expected) = (metadata.row_count, rows.len());
    let threads = opts.thread_count().min(header_rows.div_ceil(batch_rows));
    let scan = Scan {
        reader,
        source: reader.source(),
        metadata: Arc::clone(metadata),
        decoder: Arc::new(decoder),
        batch_rows,
    };

    // Pages hold varying numbers of rows, so nothing says where row `start`
    // is: a parallel read starts at the first row and drops those before it.
    // That is only worth it if it keeps most of what it reads.
    let batches = if threads <= 1 || rows.len() < rows.start {
        Box::new(scan.serial(rows)?)
    } else {
        scan.parallel(rows, threads)?
    };
    let checked = RowCountChecked {
        inner: batches,
        expected,
        seen: 0,
        done: false,
        header_rows,
    };
    Ok(Batches::new(schema, row_count, checked))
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
            Arc::clone(&self.metadata),
            reader.diagnostics().cloned(),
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

    /// The rows `rows`: those on MIX pages, which come first, read one after
    /// another, then those on the pages after them, a range of pages per job.
    /// Each page's place in the file is known whatever its type, and each row
    /// is uncompressed on its own, so jobs share nothing.
    fn parallel(&self, rows: Range<usize>, threads: usize) -> ReadResult<BatchIter> {
        let Self {
            reader, batch_rows, ..
        } = self;
        let (header, metadata) = (reader.header(), &self.metadata);
        let mix_rows = metadata.mix_data_rows.min(rows.end);
        let on_mix_pages: BatchIter = if rows.start < mix_rows {
            Box::new(self.serial(rows.start..mix_rows)?)
        } else {
            Box::new(std::iter::empty())
        };

        let data_len = self
            .source
            .byte_len()?
            .saturating_sub(header.header_length as u64);
        let total_pages = (data_len / header.page_length as u64) as usize;
        let first_page = metadata.first_data_page;
        let pages = total_pages.saturating_sub(first_page);
        let remaining = rows.end - mix_rows;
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
            metadata.row_count.saturating_sub(metadata.mix_data_rows),
            pages,
        );
        let job_pages = (batch_rows / page_rows).max(1);
        let job = Arc::new(PageJob {
            source: Arc::clone(&self.source),
            header: header.clone(),
            metadata: Arc::clone(metadata),
            endian: reader.endian(),
            format: reader.format(),
            decoder: Arc::clone(&self.decoder),
            batch_rows: *batch_rows,
            pages: first_page..total_pages,
            job_pages,
        });
        let n_jobs = pages.div_ceil(job_pages);

        let whole_file = rows.end == metadata.row_count;
        let threads = if whole_file {
            threads
        } else {
            // The jobs are started as rows are asked for: no more at once than
            // it takes to get to `end`, so a few rows don't start them all.
            threads.min(remaining.div_ceil(page_rows * job_pages) + 1)
        };
        let run: Arc<BatchJob<PageRows>> = {
            let job = Arc::clone(&job);
            Arc::new(move |i| Ok(vec![job.run(i, 0..usize::MAX)]))
        };
        // The pages of a compressed file can hold more rows than the file has.
        let end = if whole_file && metadata.compression == Compression::None {
            usize::MAX
        } else {
            rows.end
        };
        Ok(Box::new(on_mix_pages.chain(DataPages {
            jobs: job_batches(n_jobs, threads, run).enumerate(),
            job,
            diagnostics: reader.diagnostics().cloned(),
            wanted: rows.start..end,
            row: mix_rows,
            batches: VecDeque::new(),
            error: None,
        })))
    }
}

/// Decode the next `rows` rows of `data`, fewer at its end: `None` if there
/// are none. `block` is a buffer reused between calls. If a row can't be read,
/// those before it are still decoded, so that their warnings are the same
/// however the rows are split into batches.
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
        let read = data.read_rows_bulk(block_rows.min(remaining), block);
        if !block.is_empty() {
            batch
                .get_or_insert_with(|| decoder.reporting_batch(rows, data.diagnostics()))
                .push(block);
        }
        let n = read?;
        if n == 0 {
            break;
        }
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

/// Decodes the pages `pages` of a file, `job_pages` per job.
struct PageJob {
    source: Arc<dyn ReadSource>,
    header: Header,
    metadata: Arc<Metadata>,
    endian: Endian,
    format: Format,
    decoder: Arc<RowDecoder>,
    batch_rows: usize,
    pages: Range<usize>,
    job_pages: usize,
}

/// What a job read of its pages.
#[derive(Default)]
struct PageRows {
    /// Rows skipped before `batches`.
    skipped: usize,
    batches: Vec<RecordBatch>,
    /// Why it couldn't read the rows after `batches`.
    error: Option<ReadError>,
    /// Those of the rows in `batches` and before the `error`, numbered from the
    /// first row on the pages.
    warnings: Vec<WarningReport>,
}

impl PageRows {
    fn len(&self) -> usize {
        self.batches.iter().map(RecordBatch::num_rows).sum()
    }

    /// Skip the rows that aren't in `rows`, whose start is one of them.
    fn keep(&mut self, rows: Range<usize>) {
        self.skipped = rows.start;
        let mut end = 0;
        self.batches.retain_mut(|batch| {
            let start = end;
            end += batch.num_rows();
            let kept = rows.start.max(start)..rows.end.min(end);
            if !kept.is_empty() {
                *batch = batch.slice(kept.start - start, kept.len());
            }
            !kept.is_empty()
        });
    }
}

impl PageJob {
    /// Read the rows `rows` of those on the pages of job `i`.
    fn run(&self, i: usize, rows: Range<usize>) -> PageRows {
        let mut read = PageRows::default();
        let diagnostics = Arc::new(Diagnostics::new());
        read.error = self.read(i, rows, &diagnostics, &mut read).err();
        read.warnings = diagnostics.take();
        read
    }

    fn read(
        &self,
        i: usize,
        rows: Range<usize>,
        diagnostics: &Arc<Diagnostics>,
        read: &mut PageRows,
    ) -> ReadResult<()> {
        let first_page = self.pages.start + i * self.job_pages;
        let mut data = data_reader_at_page_range(
            self.source.as_ref(),
            &self.header,
            &self.metadata,
            self.endian,
            self.format,
            first_page,
            self.job_pages.min(self.pages.end - first_page),
            Some(Arc::clone(diagnostics)),
        )?;
        read.skipped = data.skip_rows(rows.start)?;
        let mut remaining = rows.len();
        let mut block = Vec::new();
        while remaining > 0 {
            let batch_rows = self.batch_rows.min(remaining);
            let Some(batch) = next_batch(&mut data, &self.decoder, batch_rows, &mut block)? else {
                break;
            };
            remaining -= batch.num_rows();
            read.batches.push(batch);
        }
        Ok(())
    }
}

/// The rows `wanted` of a file, from the jobs that read its pages in order.
///
/// Only once the rows of the jobs before are counted is it known which rows of
/// the file a job has read. If some of them aren't wanted, but have warnings or
/// an error, it is run again without them.
struct DataPages {
    jobs: Enumerate<Box<dyn Iterator<Item = ReadResult<PageRows>> + Send>>,
    job: Arc<PageJob>,
    diagnostics: Option<Arc<Diagnostics>>,
    wanted: Range<usize>,
    /// The rows of the file before those of the next job.
    row: usize,
    /// What is left to return of the last job.
    batches: VecDeque<RecordBatch>,
    error: Option<ReadError>,
}

impl Iterator for DataPages {
    type Item = ReadResult<RecordBatch>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(batch) = self.batches.pop_front() {
                return Some(Ok(batch));
            }
            if let Some(error) = self.error.take() {
                return Some(Err(error));
            }
            if self.row >= self.wanted.end {
                return None;
            }
            let (i, read) = self.jobs.next()?;
            let mut read = match read {
                Ok(read) => read,
                Err(error) => return Some(Err(error)),
            };
            let wanted = self.wanted.start.saturating_sub(self.row)..self.wanted.end - self.row;
            if read.error.is_none() && read.len() <= wanted.start {
                self.row += read.len();
                continue;
            }
            let all = wanted.start == 0 && read.len() <= wanted.end;
            if read.error.is_some() || (!all && !read.warnings.is_empty()) {
                read = self.job.run(i, wanted);
            } else if !all {
                read.keep(wanted);
            }
            let rows = read.len();
            if let Some(diagnostics) = &self.diagnostics {
                for report in &mut read.warnings {
                    for row in &mut report.locations {
                        *row += self.row;
                    }
                }
                diagnostics.merge(read.warnings);
            }
            self.row += read.skipped + rows;
            self.batches = read.batches.into();
            self.error = read.error;
        }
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
