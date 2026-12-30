//! Reads the rows of a SAS7BDAT file in batches, in parallel where the file's
//! layout allows it.

use crate::error::{ReadError, ReadResult};
use crate::output::{BatchBuilder, BatchIter, Batches, RowDecoder};
use crate::parallel::{BatchJob, job_batches};
use crate::sas::catalog::CatalogMap;
use crate::sas::columns::columns;
use crate::sas::data::DataReader;
use crate::sas::page::PageReader;
use crate::sas::reader::{Sas7bdatReader, data_reader_at_page_range};
use crate::sas::types::{Compression, Endian, Format, Header, Metadata};
use crate::source::{MAX_COMPRESSION, ReadSeek, ReadSource, plausible_rows};
use crate::{Diagnostics, ScanOptions, WarningReport};
use arrow_array::RecordBatch;
use std::collections::VecDeque;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::iter::Enumerate;
use std::ops::Range;
use std::sync::Arc;

type RowReader = DataReader<BufReader<Box<dyn ReadSeek>>>;

/// The rows `opts` asks for of the file `reader` has open, labelled with
/// `catalog` if `opts` asks for value labels, up to the row count its header
/// records: what the pages hold after those isn't read, as in ReadStat. A file
/// that yields fewer rows (truncated, or rows the reader could not find) is an
/// error, never a silently different result.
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
    let (header_rows, expected) = (metadata.row_count, rows.len());
    // No more threads than batches up to the last row: a job reads about one,
    // even if only its first rows are wanted.
    let threads = opts.thread_count().min(rows.end.div_ceil(batch_rows));
    let scan = Scan {
        reader,
        source: reader.source(),
        metadata: Arc::clone(metadata),
        decoder: Arc::new(decoder),
        batch_rows,
    };

    let batches = if threads <= 1 {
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

    /// The rows `rows`, a range of pages per job. Each page's place in the file
    /// is known whatever its type, and each row is uncompressed on its own, so
    /// jobs share nothing.
    fn parallel(&self, rows: Range<usize>, threads: usize) -> ReadResult<BatchIter> {
        let Self {
            reader, batch_rows, ..
        } = self;
        let (header, metadata) = (reader.header(), &self.metadata);

        let data_len = self
            .source
            .byte_len()?
            .saturating_sub(header.header_length as u64);
        let total_pages = (data_len / header.page_length as u64) as usize;
        let first_page = metadata.first_data_page;
        let pages = total_pages.saturating_sub(first_page);
        if pages == 0 {
            return Ok(Box::new(std::iter::empty()));
        }

        // Jobs of about a batch each.
        let page_rows = estimate_page_rows(
            self.source.as_ref(),
            header,
            reader.endian(),
            reader.format(),
            first_page,
            metadata.row_count,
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
        let job_rows = page_rows * job_pages;
        let (first_job, row) = job.find_row(rows.start, n_jobs, job_rows, threads);
        let skip = rows.start - row;

        let whole_file = rows.end == metadata.row_count;
        let threads = if whole_file {
            threads
        } else {
            // The jobs are started as rows are asked for: no more at once than
            // it takes to get to `end`, so a few rows don't start them all.
            threads.min(rows.len().div_ceil(job_rows) + 1)
        };
        let run: Arc<BatchJob<PageRows>> = {
            let (job, n) = (Arc::clone(&job), rows.len());
            Arc::new(move |i| {
                let skip = if i == 0 { skip } else { 0 };
                Ok(vec![job.run(first_job + i, skip..skip + n)])
            })
        };
        Ok(Box::new(DataPages {
            jobs: job_batches(n_jobs - first_job, threads, run).enumerate(),
            job,
            first_job,
            diagnostics: reader.diagnostics().cloned(),
            row,
            skip,
            end: rows.end,
            batches: VecDeque::new(),
            error: None,
        }))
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
    let block_rows = decoder.block_rows();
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

    /// Drop all but the first `rows` rows of `batches`.
    fn truncate(&mut self, rows: usize) {
        let mut remaining = rows;
        self.batches.retain_mut(|batch| {
            let kept = batch.num_rows().min(remaining);
            remaining -= kept;
            *batch = batch.slice(0, kept);
            kept > 0
        });
    }
}

impl PageJob {
    /// The first job with rows from the file's row `start` on, and how many
    /// rows are before those of that job.
    ///
    /// Pages hold varying numbers of rows, so nothing says where a row is: the
    /// jobs before it count theirs, which is much faster than decoding them.
    /// `job_rows` is about how many rows a job has.
    fn find_row(
        &self,
        start: usize,
        n_jobs: usize,
        job_rows: usize,
        threads: usize,
    ) -> (usize, usize) {
        let (mut first, mut row) = (0, 0);
        while row < start && first < n_jobs {
            // No more than it seems to take.
            let n = ((start - row) / job_rows + 1).min(threads);
            let jobs = first..(first + n).min(n_jobs);
            let mut counts: Vec<Option<ReadResult<usize>>> = jobs.clone().map(|_| None).collect();
            rayon::in_place_scope(|scope| {
                let mut all = jobs.clone().zip(&mut counts);
                let own = all.next();
                for (i, count) in all {
                    scope.spawn(move |_| *count = Some(self.count_rows(i)));
                }
                // The caller's thread is the one that can be interrupted, when
                // it reads from the file.
                if let Some((i, count)) = own {
                    *count = Some(self.count_rows(i));
                }
            });
            for (i, count) in jobs.zip(counts) {
                match count {
                    Some(Ok(n)) if row + n <= start => row += n,
                    // If it can't be read, reading it says why, unless that is
                    // after the row.
                    _ => return (i, row),
                }
                first = i + 1;
            }
        }
        (first, row)
    }

    /// The number of rows on the pages of job `i`.
    fn count_rows(&self, i: usize) -> ReadResult<usize> {
        Ok(self.data_reader(i, None)?.skip_rows(usize::MAX)?)
    }

    fn data_reader(
        &self,
        i: usize,
        diagnostics: Option<Arc<Diagnostics>>,
    ) -> ReadResult<RowReader> {
        let first_page = self.pages.start + i * self.job_pages;
        Ok(data_reader_at_page_range(
            self.source.as_ref(),
            &self.header,
            &self.metadata,
            self.endian,
            self.format,
            first_page,
            self.job_pages.min(self.pages.end - first_page),
            diagnostics,
        )?)
    }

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
        let mut data = self.data_reader(i, Some(Arc::clone(diagnostics)))?;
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

/// The rows of a file up to `end`, from the jobs that read its pages in order.
///
/// Only once the rows of the jobs before are counted is it known which rows of
/// the file a job has read. If some of them aren't wanted, but have warnings or
/// an error, it is run again without them.
struct DataPages {
    jobs: Enumerate<Box<dyn Iterator<Item = ReadResult<PageRows>> + Send>>,
    job: Arc<PageJob>,
    /// The job that is the first of `jobs`.
    first_job: usize,
    diagnostics: Option<Arc<Diagnostics>>,
    /// The rows of the file before those of the next job.
    row: usize,
    /// How many rows of the next job are before those wanted.
    skip: usize,
    end: usize,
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
            if self.row >= self.end {
                return None;
            }
            let (i, read) = self.jobs.next()?;
            let mut read = match read {
                Ok(read) => read,
                Err(error) => return Some(Err(error)),
            };
            let wanted = std::mem::take(&mut self.skip)..self.end - self.row;
            let all = read.len() <= wanted.len();
            if read.error.is_some() || (!all && !read.warnings.is_empty()) {
                read = self.job.run(self.first_job + i, wanted);
            } else if !all {
                read.truncate(wanted.len());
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

/// Errors when the batches add up to fewer than `expected` rows.
struct RowCountChecked {
    inner: BatchIter,
    expected: usize,
    seen: usize,
    done: bool,
    header_rows: usize,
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
                Some(Ok(batch))
            }
            Some(Err(e)) => {
                self.done = true;
                Some(Err(e))
            }
            None => {
                self.done = true;
                (self.seen < self.expected)
                    .then(|| Err(ReadError::MissingRows(self.header_rows as u64)))
            }
        }
    }
}
