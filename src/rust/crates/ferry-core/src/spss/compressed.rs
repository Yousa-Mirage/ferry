//! The rows of a compressed SPSS file: a .sav's are bytecode, which a .zsav
//! compresses further with zlib.

use crate::error::{ReadError, ReadResult};
use crate::output::{BatchIter, Batches, RowDecoder};
use crate::parallel::{BatchJob, MIN_PARALLEL_ROWS, ParallelBatches, job_batches};
use crate::source::{MAX_COMPRESSION, ReadSeek, ReadSource, plausible_rows, read_bytes};
use crate::spss::error::{Error, Result};
use crate::spss::reader::SpssReader;
use crate::spss::types::{Endian, Header, Metadata, SAV_MISSING_DOUBLE};
use arrow_array::RecordBatch;
use flate2::{Decompress, FlushDecompress, Status};
use rayon::prelude::*;
use std::collections::VecDeque;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::ops::Range;
use std::sync::{Arc, Mutex};

/// The `rows` of the compressed file `reader` has open, decoded by `decoder`.
pub(crate) fn batches(
    reader: &SpssReader,
    mut decoder: RowDecoder,
    rows: Range<usize>,
    batch_rows: usize,
    threads: usize,
) -> ReadResult<Batches> {
    let (metadata, source) = (reader.metadata(), reader.source());
    let row_len = decoder.row_len();
    let schema = decoder.schema();
    if rows.is_empty() || row_len == 0 {
        return Ok(Batches::empty(schema));
    }
    let threads = if rows.len() < MIN_PARALLEL_ROWS {
        1
    } else {
        threads
    };
    // Rows can be much longer than the columns that are read of them.
    let kept = decoder.keep_only_cells();
    // To uncompress rows in parallel, one thread has to go over all of them
    // first, to find where the ones of each batch start. If it keeps little of
    // them, it can as well uncompress that, which takes less memory.
    let index = threads > 1 && decoder.row_len() > row_len / 8;
    let compressed =
        CompressedRows::open(source.as_ref(), metadata, reader.header(), &kept, threads)?;
    let row_count = plausible_rows(rows.len(), row_len, source.byte_len()?, MAX_COMPRESSION);
    let group_batches = (GROUP_BYTES / batch_rows.saturating_mul(row_len))
        .max(MIN_GROUP_BATCHES)
        .min(threads);
    let n_jobs = rows
        .len()
        .div_ceil(batch_rows.saturating_mul(group_batches));
    let mut groups = BatchGroups {
        input: RowGroups {
            rows: compressed,
            to_skip: rows.start,
            remaining: rows.len(),
            recorded: metadata.row_count,
            batch_rows,
            batches: group_batches,
            index,
        },
        decoder,
        parallel: threads > 1,
        group: Vec::new(),
        failed: None,
    };
    // By the caller's thread, the only one that can be interrupted, as it can
    // take long to get to the first rows.
    let first = groups.input.next_group();
    groups.set_next(first);
    if threads > 1 && groups.input.remaining > 0 {
        groups.input.rows.read_ahead(source, threads)?;
    }
    let groups = Mutex::new(groups);
    // One job at a time, as each goes on where the one before ended. It uses
    // all threads itself, while the caller has the batches of that one.
    let job: Arc<BatchJob> = Arc::new(move |_| match groups.lock() {
        Ok(mut groups) => groups.next_batches(),
        Err(_) => Err(ReadError::Bug("a job panicked".to_string())),
    });
    let batches: BatchIter = if threads > 1 {
        Box::new(ParallelBatches::new(n_jobs, 1, job))
    } else {
        job_batches(n_jobs, 1, job)
    };
    Ok(Batches::new(schema, row_count, batches))
}

/// How many bytes of rows a group of batches has at most, as long as it has
/// `MIN_GROUP_BATCHES`: a few groups are in memory at a time, and the batches
/// of wide files are large.
const GROUP_BYTES: usize = 32 << 20;
const MIN_GROUP_BATCHES: usize = 2;

/// The rows of a batch.
enum BatchRows {
    Uncompressed(Vec<u8>),
    /// This many rows, in memory but compressed.
    Compressed(Box<CompressedRows>, usize),
}

/// The rows of a compressed file, in groups of a few batches.
struct RowGroups {
    rows: CompressedRows,
    to_skip: usize,
    remaining: usize,
    /// The file's rows by its header.
    recorded: u64,
    batch_rows: usize,
    /// Batches in a group.
    batches: usize,
    /// Whether to only find where the rows of each batch are.
    index: bool,
}

impl RowGroups {
    /// The batches of the next group: none at the end.
    fn next_group(&mut self) -> Result<Vec<BatchRows>> {
        if self.to_skip > 0 {
            let n = self.rows.skip_rows(self.to_skip)?;
            self.check_read(n, self.to_skip)?;
            self.to_skip = 0;
        }
        let mut group = Vec::with_capacity(self.batches);
        while group.len() < self.batches && self.remaining > 0 {
            let want = self.batch_rows.min(self.remaining);
            let (n, batch) = if self.index {
                let (n, rows) = self.rows.index_rows(want)?;
                (n, BatchRows::Compressed(Box::new(rows), n))
            } else {
                let mut rows = Vec::with_capacity(want * self.rows.kept_len);
                let n = self.rows.read_rows(&mut rows, want)?;
                (n, BatchRows::Uncompressed(rows))
            };
            self.check_read(n, want)?;
            self.remaining -= want;
            group.push(batch);
        }
        Ok(group)
    }

    /// An error if the data ended before the `want` rows that were to be read,
    /// after `n` of them.
    fn check_read(&self, n: usize, want: usize) -> Result<()> {
        if n == want {
            return Ok(());
        }
        if self.rows.cut_off {
            return Err(Error::unexpected_end());
        }
        Err(Error::MissingRows(self.recorded))
    }
}

/// The batches of a compressed file, in groups. One thread has to go over its
/// rows in order, as nothing says where one starts, but they can then be
/// decoded in parallel: while the batches of one group are, it goes over the
/// next.
struct BatchGroups {
    input: RowGroups,
    decoder: RowDecoder,
    parallel: bool,
    /// The batches to decode next, which have been read ahead.
    group: Vec<BatchRows>,
    /// What stopped the rows from being read, once the ones before it are out.
    failed: Option<ReadError>,
}

impl BatchGroups {
    /// The batches of the next group.
    fn next_batches(&mut self) -> ReadResult<Vec<RecordBatch>> {
        if let Some(e) = self.failed.take() {
            return Err(e);
        }
        let group = std::mem::take(&mut self.group);
        let (input, decoder) = (&mut self.input, &self.decoder);
        let decode = |rows: BatchRows| decode_batch(rows, decoder);
        if !self.parallel {
            let decoded = group.into_iter().map(decode).collect();
            let next = input.next_group();
            self.set_next(next);
            return decoded;
        }
        let (next, decoded) = rayon::join(
            || input.next_group(),
            || {
                let batches = group.into_par_iter().map(decode);
                batches.collect::<ReadResult<Vec<_>>>()
            },
        );
        self.set_next(next);
        decoded
    }

    fn set_next(&mut self, group: Result<Vec<BatchRows>>) {
        match group {
            Ok(group) => self.group = group,
            Err(e) => self.failed = Some(e.into()),
        }
    }
}

fn decode_batch(rows: BatchRows, decoder: &RowDecoder) -> ReadResult<RecordBatch> {
    match rows {
        BatchRows::Uncompressed(rows) => {
            let mut batch = decoder.batch(rows.len() / decoder.row_len());
            batch.push(&rows);
            batch.finish()
        }
        BatchRows::Compressed(mut rows, n_rows) => {
            let mut batch = decoder.batch(n_rows);
            let block_rows = decoder.block_rows().min(n_rows);
            let mut block = Vec::with_capacity(block_rows * decoder.row_len());
            while batch.rows() < n_rows {
                block.clear();
                let n = rows.read_rows(&mut block, block_rows.min(n_rows - batch.rows()))?;
                if n == 0 {
                    return Err(ReadError::Bug("indexed rows are missing".to_string()));
                }
                batch.push(&block);
            }
            batch.finish()
        }
    }
}

/// Size of the blocks read from a bytecode-compressed .sav one after another:
/// small enough for the next one to get the memory of the one before. Like
/// [`SAV_AHEAD_BLOCK`] a multiple of 8, so blocks never split one of the
/// format's 8-byte units.
const SAV_READ_BLOCK: usize = 1 << 20;

/// Size of the blocks that other threads read ahead, each of which opens the
/// file.
const SAV_AHEAD_BLOCK: usize = 8 << 20;

/// Where [`CompressedRows`] gets its next block of bytecode from.
enum BytecodeBlocks {
    /// .sav: the data section, read straight from the file.
    Sav {
        reader: BufReader<Box<dyn ReadSeek>>,
    },
    /// .zsav: zlib blocks listed in the trailer. `ahead` blocks are inflated
    /// at a time, in parallel; the inflated ones wait in `pending`.
    Zsav {
        reader: BufReader<Box<dyn ReadSeek>>,
        entries: Vec<ZsavBlock>,
        next: usize,
        ahead: usize,
        pending: VecDeque<Vec<u8>>,
    },
    /// Either, after [`Self::read_ahead`]: the blocks that were `pending`, then
    /// those that jobs of the thread pool read.
    Ahead {
        pending: VecDeque<Vec<u8>>,
        blocks: ParallelBatches<Result<Vec<u8>>>,
    },
    /// Blocks that have been read.
    Loaded(VecDeque<Block>),
}

/// A block of bytecode, shared by the batches whose rows are in it.
type Block = Arc<Vec<u8>>;

impl BytecodeBlocks {
    /// The next block of bytecode, or `None` at the end of the data.
    fn next_block(&mut self) -> Result<Option<Block>> {
        match self {
            BytecodeBlocks::Sav { reader } => {
                let mut block = Vec::with_capacity(SAV_READ_BLOCK);
                (&mut *reader)
                    .take(SAV_READ_BLOCK as u64)
                    .read_to_end(&mut block)?;
                Ok((!block.is_empty()).then(|| Arc::new(block)))
            }
            BytecodeBlocks::Zsav {
                reader,
                entries,
                next,
                ahead,
                pending,
            } => {
                if pending.is_empty() && *next < entries.len() {
                    let end = (*next + *ahead).min(entries.len());
                    let mut compressed = Vec::with_capacity(end - *next);
                    for entry in &entries[*next..end] {
                        reader.seek(SeekFrom::Start(entry.start))?;
                        let buf = read_bytes(reader, entry.compressed_len)?;
                        compressed.push((buf, entry.len));
                    }
                    *next = end;
                    let inflated = compressed
                        .par_iter()
                        .map(|(buf, size)| inflate_zsav_block(buf, *size))
                        .collect::<Result<Vec<_>>>()?;
                    pending.extend(inflated);
                }
                Ok(pending.pop_front().map(Arc::new))
            }
            BytecodeBlocks::Ahead { pending, blocks } => {
                if let Some(block) = pending.pop_front() {
                    return Ok(Some(Arc::new(block)));
                }
                match blocks.next() {
                    None => Ok(None),
                    Some(Ok(block)) => Ok(Some(Arc::new(block?))),
                    Some(Err(e)) => Err(Error::Bug(e.to_string())),
                }
            }
            BytecodeBlocks::Loaded(blocks) => Ok(blocks.pop_front()),
        }
    }

    /// The blocks that come next, read from `source`, which this reads from too,
    /// by up to `threads` other threads while the ones before are gone over.
    fn read_ahead(self, source: Arc<dyn ReadSource>, threads: usize) -> Result<Self> {
        /// The system copies a file faster than one thread goes over it.
        const SAV_THREADS: usize = 2;
        match self {
            BytecodeBlocks::Sav { mut reader } => {
                let start = reader.stream_position()?;
                let len = source.byte_len()?.saturating_sub(start);
                let n_blocks = len.div_ceil(SAV_AHEAD_BLOCK as u64) as usize;
                let read = move |i: usize| {
                    let mut reader = source.open_reader()?;
                    reader.seek(SeekFrom::Start(start + (i * SAV_AHEAD_BLOCK) as u64))?;
                    let mut block = Vec::with_capacity(SAV_AHEAD_BLOCK);
                    reader
                        .take(SAV_AHEAD_BLOCK as u64)
                        .read_to_end(&mut block)?;
                    Ok(block)
                };
                Ok(Self::Ahead {
                    pending: VecDeque::new(),
                    blocks: blocks_ahead(n_blocks, threads.min(SAV_THREADS), read),
                })
            }
            BytecodeBlocks::Zsav {
                entries,
                next,
                pending,
                ..
            } => {
                let n_blocks = entries.len().saturating_sub(next);
                let read = move |i: usize| {
                    let entry = &entries[next + i];
                    let mut reader = source.open_reader()?;
                    reader.seek(SeekFrom::Start(entry.start))?;
                    let compressed = read_bytes(&mut reader, entry.compressed_len)?;
                    inflate_zsav_block(&compressed, entry.len)
                };
                Ok(Self::Ahead {
                    pending,
                    blocks: blocks_ahead(n_blocks, threads, read),
                })
            }
            other => Ok(other),
        }
    }
}

/// The blocks that `read` returns for each number below `n_blocks`, read by
/// `threads` jobs at a time.
fn blocks_ahead(
    n_blocks: usize,
    threads: usize,
    read: impl Fn(usize) -> Result<Vec<u8>> + Send + Sync + 'static,
) -> ParallelBatches<Result<Vec<u8>>> {
    ParallelBatches::new(n_blocks, threads, Arc::new(move |i| Ok(vec![read(i)])))
}

/// How many times shorter zlib can make data at most.
const MAX_ZLIB_RATIO: usize = 1032;

/// The `size` bytes that `compressed` is made from.
fn inflate_zsav_block(compressed: &[u8], size: usize) -> Result<Vec<u8>> {
    // One byte more shows that the block is longer.
    let mut out = Vec::with_capacity(size.min(MAX_ZLIB_RATIO * compressed.len()) + 1);
    // All at once, which is faster than to read it from a decoder.
    let status = Decompress::new(true)
        .decompress_vec(compressed, &mut out, FlushDecompress::Finish)
        .map_err(|e| Error::Parse(e.to_string()))?;
    if status != Status::StreamEnd && out.len() <= size {
        return Err(Error::unexpected_end());
    }
    if out.len() != size {
        return Err(Error::Parse("zsav block size mismatch".to_string()));
    }
    Ok(out)
}

/// Uncompressed rows of a bytecode-compressed (.sav) or zlib-compressed
/// (.zsav) data section, in file order.
pub(crate) struct CompressedRows {
    blocks: BytecodeBlocks,
    stream: SavRowStream,
    block: Block,
    block_pos: usize,
    /// The blocks after `block` that were gone over since `index_rows()` began.
    indexed: Option<VecDeque<Block>>,
    record_len: usize,
    /// The parts of a row, and the bytes of those that are kept.
    parts: Arc<[RowPart]>,
    kept_len: usize,
    done: bool,
    /// Whether a code ends the data, as in a .sav.
    has_end_code: bool,
    /// The file ended without that code.
    cut_off: bool,
    /// The data ended inside of a row.
    pub(crate) ended_in_row: bool,
}

impl CompressedRows {
    /// The rows in `source`, of which only the bytes `kept` are: ranges in
    /// ascending order that start and end at multiples of 8. `ahead` blocks of
    /// a .zsav are inflated at a time.
    pub(crate) fn open(
        source: &dyn ReadSource,
        metadata: &Metadata,
        header: &Header,
        kept: &[Range<usize>],
        ahead: usize,
    ) -> Result<Self> {
        let record_len = metadata.row_len();
        let mut reader = BufReader::with_capacity(64 * 1024, source.open_reader()?);
        reader.seek(SeekFrom::Start(metadata.data_start()?))?;
        let blocks = match header.compression {
            1 => BytecodeBlocks::Sav { reader },
            2 => {
                let entries = read_zsav_index(&mut reader, header.endian)?;
                BytecodeBlocks::Zsav {
                    reader,
                    entries,
                    next: 0,
                    ahead: ahead.max(1),
                    pending: VecDeque::new(),
                }
            }
            other => {
                return Err(Error::Parse(format!("unknown compression {other}")));
            }
        };
        Ok(Self {
            blocks,
            stream: SavRowStream::new(header.endian, header.bias),
            block: Block::default(),
            block_pos: 0,
            indexed: None,
            record_len,
            parts: row_parts(record_len, kept).into(),
            kept_len: kept.iter().map(Range::len).sum(),
            done: false,
            has_end_code: header.compression == 1,
            cut_off: false,
            ended_in_row: false,
        })
    }

    /// From now on, have up to `threads` other threads read what comes next
    /// from `source`, the file these rows are of, while this goes over what
    /// they have read.
    fn read_ahead(&mut self, source: Arc<dyn ReadSource>, threads: usize) -> Result<()> {
        let blocks = BytecodeBlocks::Loaded(VecDeque::new());
        let blocks = std::mem::replace(&mut self.blocks, blocks);
        self.blocks = blocks.read_ahead(source, threads)?;
        Ok(())
    }

    /// Append what is kept of up to `max_rows` rows to `out`; returns how many
    /// rows were added (fewer only at the end of the data).
    pub(crate) fn read_rows(&mut self, out: &mut Vec<u8>, max_rows: usize) -> Result<usize> {
        // Whole rows are uncompressed many at a time, but few enough to stay in
        // the CPU's cache since they were allocated.
        const RUN_BYTES: usize = 64 << 10;
        let whole_rows = self.kept_len == self.record_len;
        let run_rows = if whole_rows {
            (RUN_BYTES / self.record_len.max(1)).max(1)
        } else {
            1
        };
        let mut added = 0;
        while added < max_rows && !self.done {
            let rows = run_rows.min(max_rows - added);
            let start = out.len();
            out.resize(start + rows * self.kept_len, 0);
            let read = if whole_rows {
                let len = self.run(rows * self.record_len, Some(&mut out[start..]))?;
                self.end_row(len)
            } else {
                usize::from(self.read_parts(&mut out[start..])?)
            };
            // Drop a partial row.
            out.truncate(start + read * self.kept_len);
            added += read;
        }
        Ok(added)
    }

    /// Skip up to `max_rows` rows; returns how many there were (fewer only at
    /// the end of the data).
    pub(crate) fn skip_rows(&mut self, max_rows: usize) -> Result<usize> {
        let max_rows = max_rows.min(usize::MAX / self.record_len.max(1));
        let len = self.run(max_rows * self.record_len, None)?;
        Ok(self.end_row(len))
    }

    /// Skip up to `max_rows` rows, and return how many there were, and a reader
    /// of these rows, which are in memory.
    fn index_rows(&mut self, max_rows: usize) -> Result<(usize, Self)> {
        let (stream, block) = (self.stream.clone(), Arc::clone(&self.block));
        let block_pos = self.block_pos;
        self.indexed = Some(VecDeque::new());
        let n = self.skip_rows(max_rows)?;
        let rows = Self {
            blocks: BytecodeBlocks::Loaded(self.indexed.take().unwrap_or_default()),
            stream,
            block,
            block_pos,
            indexed: None,
            record_len: self.record_len,
            parts: Arc::clone(&self.parts),
            kept_len: self.kept_len,
            done: false,
            has_end_code: self.has_end_code,
            cut_off: false,
            ended_in_row: false,
        };
        Ok((n, rows))
    }

    /// Write what is kept of the next row to `out`. `false` if the data ends
    /// before the end of the row.
    fn read_parts(&mut self, out: &mut [u8]) -> Result<bool> {
        // Bytes of the row that are done, and of `out` that are written.
        let (mut row_pos, mut out_pos) = (0, 0);
        // By index, as to clone the `Arc`, which all threads share, for each
        // row would have them wait for each other.
        for i in 0..self.parts.len() {
            let part = self.parts[i];
            let len = if part.kept {
                let start = out_pos;
                out_pos += part.len;
                self.run(part.len, Some(&mut out[start..out_pos]))?
            } else {
                self.run(part.len, None)?
            };
            row_pos += len;
            if len < part.len {
                self.end_row(row_pos);
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The whole rows in `len` bytes, the last ones read. If there is part of
    /// another, the data ended in it.
    fn end_row(&mut self, len: usize) -> usize {
        self.ended_in_row |= !len.is_multiple_of(self.record_len.max(1));
        len / self.record_len.max(1)
    }

    /// Uncompress the next `len` bytes of the rows to `out`, or skip them if
    /// there is none. Returns how many there were: fewer only at the end of
    /// the data.
    fn run(&mut self, len: usize, mut out: Option<&mut [u8]>) -> Result<usize> {
        let mut pos = 0;
        while !self.done {
            let (input, input_pos) = (&self.block[..], &mut self.block_pos);
            let status = match &mut out {
                Some(out) => self.stream.decompress(input, input_pos, out, &mut pos),
                None => self.stream.skip(input, input_pos, len, &mut pos),
            };
            match status {
                StreamStatus::Finished => break,
                StreamStatus::NeedData => match self.blocks.next_block()? {
                    Some(block) => {
                        if let Some(indexed) = &mut self.indexed {
                            indexed.push_back(Arc::clone(&block));
                        }
                        self.block = block;
                        self.block_pos = 0;
                    }
                    None => {
                        self.done = true;
                        self.cut_off = self.has_end_code;
                        // With a code whose value is missing, a row has begun too.
                        self.ended_in_row =
                            self.block_pos < self.block.len() || self.stream.control_i < 8;
                    }
                },
                StreamStatus::FinishedAll => self.done = true,
            }
        }
        Ok(pos)
    }
}

/// Some bytes of a row, a multiple of 8, and whether they are kept.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RowPart {
    len: usize,
    kept: bool,
}

/// The parts of a row of `row_len` bytes of which `kept` are kept: ranges in
/// ascending order.
fn row_parts(row_len: usize, kept: &[Range<usize>]) -> Vec<RowPart> {
    let mut parts = Vec::new();
    let mut end = 0;
    let mut push = |range: Range<usize>, kept| {
        if !range.is_empty() {
            parts.push(RowPart {
                len: range.len(),
                kept,
            });
        }
    };
    for range in kept {
        push(end..range.start, false);
        push(range.clone(), true);
        end = range.end;
    }
    push(end..row_len, false);
    parts
}

enum StreamStatus {
    /// The input ends before the bytes asked for do.
    NeedData,
    /// The bytes asked for are done.
    Finished,
    /// The data ends here.
    FinishedAll,
}

#[derive(Clone)]
struct SavRowStream {
    control_chunk: [u8; 8],
    control_i: usize,
    /// What each code stands for, but for 0, 252 and 253.
    values: Arc<[[u8; 8]; 256]>,
}

impl SavRowStream {
    fn new(endian: Endian, bias: f64) -> Self {
        let to_bytes = |bits: u64| match endian {
            Endian::Little => bits.to_le_bytes(),
            Endian::Big => bits.to_be_bytes(),
        };
        let mut values = [[0; 8]; 256];
        for (value, code) in values.iter_mut().zip(0..=u8::MAX) {
            *value = match code {
                254 => [b' '; 8],
                255 => to_bytes(SAV_MISSING_DOUBLE),
                _ => to_bytes((f64::from(code) - bias).to_bits()),
            };
        }
        Self {
            control_chunk: [0u8; 8],
            control_i: 8,
            values: Arc::new(values),
        }
    }

    /// Read the next 8 codes if the ones before are used up. `false` if
    /// `input` ends before them.
    #[inline]
    fn read_codes(&mut self, input: &[u8], input_offset: &mut usize) -> bool {
        if self.control_i == 8 {
            if *input_offset + 8 > input.len() {
                return false;
            }
            self.control_chunk
                .copy_from_slice(&input[*input_offset..*input_offset + 8]);
            *input_offset += 8;
            self.control_i = 0;
        }
        true
    }

    /// Whether the next 8 codes are all left, and none of them ends the data.
    #[inline]
    fn has_whole_chunk(&self) -> bool {
        self.control_i == 0 && !self.control_chunk.contains(&252)
    }

    /// Go over `len` bytes of rows, of which `done` are, without writing them.
    fn skip(
        &mut self,
        input: &[u8],
        input_offset: &mut usize,
        len: usize,
        done: &mut usize,
    ) -> StreamStatus {
        loop {
            // Many values in a row that are all stored: as this is a branch,
            // the CPU goes on with the next codes without waiting for these,
            // which would tell it where the next ones are.
            while self.control_i == 8
                && len.saturating_sub(*done) >= 64
                && let Some(next) = input.get(*input_offset..*input_offset + 72)
                && next[..8] == [253; 8]
            {
                *input_offset += 72;
                *done += 64;
            }
            if *done >= len {
                return StreamStatus::Finished;
            }
            if !self.read_codes(input, input_offset) {
                return StreamStatus::NeedData;
            }

            // Usually, skip the values of 8 codes at once.
            if len - *done >= 64 && self.has_whole_chunk() {
                let count = |is: fn(u8) -> bool| {
                    let codes = self.control_chunk.iter();
                    codes.map(|&code| usize::from(is(code))).sum::<usize>()
                };
                let stored = 8 * count(|code| code == 253);
                if *input_offset + stored <= input.len() {
                    *input_offset += stored;
                    *done += 8 * count(|code| code != 0);
                    self.control_i = 8;
                    continue;
                }
            }

            while self.control_i < 8 && *done < len {
                match self.control_chunk[self.control_i] {
                    0 => {}
                    252 => {
                        self.control_i += 1;
                        return StreamStatus::FinishedAll;
                    }
                    253 => {
                        if *input_offset + 8 > input.len() {
                            return StreamStatus::NeedData;
                        }
                        *input_offset += 8;
                        *done += 8;
                    }
                    _ => *done += 8,
                }
                self.control_i += 1;
            }
        }
    }

    /// Write the next bytes of rows to `out`, of which `out_offset` bytes are.
    fn decompress(
        &mut self,
        input: &[u8],
        input_offset: &mut usize,
        out: &mut [u8],
        out_offset: &mut usize,
    ) -> StreamStatus {
        loop {
            // Many values in a row that are all stored can be copied as they are.
            while self.control_i == 8
                && let Some(next) = input.get(*input_offset..*input_offset + 72)
                && next[..8] == [253; 8]
                && let Some(cells) = out.get_mut(*out_offset..*out_offset + 64)
            {
                cells.copy_from_slice(&next[8..]);
                *input_offset += 72;
                *out_offset += 64;
            }
            if *out_offset >= out.len() {
                return StreamStatus::Finished;
            }
            if !self.read_codes(input, input_offset) {
                return StreamStatus::NeedData;
            }

            // Usually, write the values of 8 codes at once.
            if self.has_whole_chunk()
                && let Some(stored) = input.get(*input_offset..*input_offset + 64)
                && let Some(cells) = out.get_mut(*out_offset..*out_offset + 64)
            {
                let (stored, cells) = (stored.as_chunks::<8>().0, cells.as_chunks_mut::<8>().0);
                let (mut used, mut written) = (0, 0);
                // Without branches, as which codes come next is random: a code
                // to be ignored is written too, but then overwritten.
                for &code in &self.control_chunk {
                    let is_stored = code == 253;
                    cells[written] = if is_stored {
                        stored[used]
                    } else {
                        self.values[usize::from(code)]
                    };
                    used += usize::from(is_stored);
                    written += usize::from(code != 0);
                }
                *input_offset += 8 * used;
                *out_offset += 8 * written;
                self.control_i = 8;
                continue;
            }

            while self.control_i < 8 && *out_offset < out.len() {
                let code = self.control_chunk[self.control_i];
                let cell = *out_offset..*out_offset + 8;
                match code {
                    0 => {}
                    252 => {
                        self.control_i += 1;
                        return StreamStatus::FinishedAll;
                    }
                    253 => {
                        let Some(value) = input.get(*input_offset..*input_offset + 8) else {
                            return StreamStatus::NeedData;
                        };
                        out[cell].copy_from_slice(value);
                        *input_offset += 8;
                        *out_offset += 8;
                    }
                    _ => {
                        out[cell].copy_from_slice(&self.values[usize::from(code)]);
                        *out_offset += 8;
                    }
                }
                self.control_i += 1;
            }
        }
    }
}

/// A zlib block of a .zsav: where it starts, and its lengths.
struct ZsavBlock {
    start: u64,
    compressed_len: usize,
    len: usize,
}

/// The blocks of a .zsav, from the index at its end, which the header at the
/// start of the data points to. `reader` must be there, with nothing buffered.
///
/// Reads around `reader`'s buffer, which would be filled for a 24-byte header
/// only to be thrown away.
fn read_zsav_index(
    reader: &mut BufReader<Box<dyn ReadSeek>>,
    endian: Endian,
) -> Result<Vec<ZsavBlock>> {
    const HEADER_LEN: usize = 24;
    const ENTRY_LEN: usize = 24;
    let file = reader.get_mut();
    let start = file.stream_position()?;
    let mut header = [0u8; HEADER_LEN];
    // The header's own offset, the index's, and the index's length.
    file.read_exact(&mut header)?;
    if read_u64(&header, 0, endian) != start {
        return Err(Error::Parse("invalid zsav header offset".to_string()));
    }

    file.seek(SeekFrom::Start(read_u64(&header, 8, endian)))?;
    // The bias, a zero, the block size and the number of blocks.
    file.read_exact(&mut header)?;
    let n_blocks = usize::try_from(read_i32(&header, 20, endian))
        .map_err(|_| Error::Parse("negative zsav block count".to_string()))?;

    let entries = read_bytes(file, n_blocks * ENTRY_LEN)?;
    let block_len = |entry: &[u8], at: usize| {
        usize::try_from(read_i32(entry, at, endian))
            .map_err(|_| Error::Parse("negative zsav block size".to_string()))
    };
    let (entries, _) = entries.as_chunks::<ENTRY_LEN>();
    entries
        .iter()
        .map(|entry| {
            Ok(ZsavBlock {
                start: read_u64(entry, 8, endian),
                compressed_len: block_len(entry, 20)?,
                len: block_len(entry, 16)?,
            })
        })
        .collect()
}

fn read_u64(bytes: &[u8], at: usize, endian: Endian) -> u64 {
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&bytes[at..at + 8]);
    match endian {
        Endian::Little => u64::from_le_bytes(buf),
        Endian::Big => u64::from_be_bytes(buf),
    }
}

fn read_i32(bytes: &[u8], at: usize, endian: Endian) -> i32 {
    let mut buf = [0u8; 4];
    buf.copy_from_slice(&bytes[at..at + 4]);
    match endian {
        Endian::Little => i32::from_le_bytes(buf),
        Endian::Big => i32::from_be_bytes(buf),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;
    use crate::source::InMemorySource;
    use crate::spss::columns::tests::number;
    use crate::spss::data::count_rows;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    fn header(compression: i32) -> Header {
        Header {
            endian: Endian::Little,
            compression,
            row_count: -1,
            bias: 100.0,
            file_label: Vec::new(),
        }
    }

    /// What a file whose rows have two numbers says about them.
    fn metadata() -> Metadata {
        Metadata {
            variables: vec![number(0), number(1)],
            data_offset: Some(0),
            ..Metadata::default()
        }
    }

    /// The number of rows of two numbers in `data`, the data section of a file.
    fn count(compression: i32, data: Vec<u8>) -> Result<u64> {
        let source = InMemorySource::new(data);
        count_rows(&source, &metadata(), &header(compression), usize::MAX, 1)
    }

    /// The first `n` rows of two numbers of a .zsav with these uncompressed blocks.
    fn rows(blocks: &[&[u8]], n: usize) -> Vec<[u8; 16]> {
        let source = InMemorySource::new(zsav(blocks));
        let two_numbers = [0..8, 8..16];
        let mut rows =
            CompressedRows::open(&source, &metadata(), &header(2), &two_numbers, 1).unwrap();
        let mut out = Vec::new();
        assert_eq!(rows.read_rows(&mut out, n).unwrap(), n);
        out.as_chunks().0.to_vec()
    }

    fn row(a: f64, b: f64) -> [u8; 16] {
        let mut row = [0; 16];
        row[..8].copy_from_slice(&a.to_le_bytes());
        row[8..].copy_from_slice(&b.to_le_bytes());
        row
    }

    /// The data section of a .zsav with these uncompressed blocks.
    fn zsav(blocks: &[&[u8]]) -> Vec<u8> {
        let mut compressed = Vec::new();
        let mut entries = Vec::new();
        for block in blocks {
            let mut encoder = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(block).unwrap();
            let zlib = encoder.finish().unwrap();
            let start = 24 + compressed.len() as u64;
            entries.extend([0u64.to_le_bytes(), start.to_le_bytes()].concat());
            entries.extend((block.len() as i32).to_le_bytes());
            entries.extend((zlib.len() as i32).to_le_bytes());
            compressed.extend(zlib);
        }
        let index = 24 + compressed.len() as u64;
        let index_len = 24 + entries.len() as u64;
        [
            &[0, index, index_len].map(u64::to_le_bytes).concat()[..],
            &compressed,
            &[(-100i64).to_le_bytes(), [0; 8]].concat(),
            &0x3f_f000i32.to_le_bytes(),
            &(blocks.len() as i32).to_le_bytes(),
            &entries,
        ]
        .concat()
    }

    #[test]
    fn a_zlib_block_must_be_whole_and_of_the_size_recorded() {
        let block: Vec<u8> = (0..100_000u32)
            .flat_map(|i| i.wrapping_mul(i).to_le_bytes())
            .collect();
        let mut encoder = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&block).unwrap();
        let zlib = encoder.finish().unwrap();
        let size = block.len();
        let kind = |zlib: &[u8], size| inflate_zsav_block(zlib, size).unwrap_err().kind();

        assert_eq!(inflate_zsav_block(&zlib, size).unwrap(), block);
        // What follows the block isn't a part of it.
        let longer = [&zlib[..], b"more"].concat();
        assert_eq!(inflate_zsav_block(&longer, size).unwrap(), block);

        for wrong in [0, 1, size - 1, size + 1, usize::MAX] {
            assert_eq!(kind(&zlib, wrong), ErrorKind::Damaged, "{wrong}");
        }
        // The last 4 bytes are a checksum.
        for len in [0, 1, 2, 1000, zlib.len() - 4, zlib.len() - 1] {
            assert_eq!(kind(&zlib[..len], size), ErrorKind::TRUNCATED, "{len}");
        }
        for at in [0, zlib.len() - 1] {
            let mut damaged = zlib.clone();
            damaged[at] ^= 0xff;
            assert_eq!(kind(&damaged, size), ErrorKind::Damaged, "{at}");
        }
    }

    #[test]
    fn data_that_ends_in_a_row_has_no_row_count() {
        // Codes 101 and 102 are 1 and 2; an 8-byte number follows a code 253.
        let whole: &[u8] = &[101, 102, 101, 102, 0, 0, 0, 0];
        let part_of_a_row: &[u8] = &[101, 102, 101, 0, 0, 0, 0, 0];
        let end_in_a_row: &[u8] = &[101, 102, 101, 252, 0, 0, 0, 0];
        let number_missing: &[u8] = &[101, 102, 253, 0, 0, 0, 0, 0];
        let part_of_the_codes: &[u8] = &[101, 102, 101, 102, 0, 0, 0, 0, 101];

        assert_eq!(count(1, whole.to_vec()).unwrap(), 2);
        assert_eq!(count(2, zsav(&[whole, whole])).unwrap(), 4);
        for data in [
            part_of_a_row,
            end_in_a_row,
            number_missing,
            part_of_the_codes,
        ] {
            assert!(count(1, data.to_vec()).is_err(), "{data:?}");
            assert!(count(2, zsav(&[data])).is_err(), "{data:?}");
            assert!(count(2, zsav(&[whole, data])).is_err(), "{data:?}");
        }
    }

    #[test]
    fn uncompressed_data_that_ends_in_a_row_has_no_row_count() {
        assert_eq!(count(0, vec![0; 32]).unwrap(), 2);
        assert!(count(0, vec![0; 31]).is_err());
        assert!(count(0, vec![0; 24]).is_err());
    }

    /// `n` rows of `cells` numbers, and their bytecode: of all kinds of codes,
    /// with some to be ignored between them, and the one that ends the data.
    fn encoded_rows(n: usize, cells: usize) -> (Vec<Vec<[u8; 8]>>, Vec<u8>) {
        let mut rows = Vec::new();
        let mut units: Vec<(u8, Option<[u8; 8]>)> = Vec::new();
        for row in 0..n {
            let mut cells_of_row = Vec::new();
            for cell in 0..cells {
                let i = row * cells + cell;
                // Long runs of one kind, and mixed ones.
                let kind = if i % 97 < 50 { i / 97 } else { i * i / 7 };
                let (code, bytes) = match kind % 5 {
                    0 => (253, (i as f64 + 0.5).to_le_bytes()),
                    1 => (254, *b"        "),
                    2 => (255, SAV_MISSING_DOUBLE.to_le_bytes()),
                    _ => (101 + (i % 100) as u8, ((1 + i % 100) as f64).to_le_bytes()),
                };
                if i % 61 == 0 {
                    units.push((0, None));
                }
                units.push((code, (code == 253).then_some(bytes)));
                cells_of_row.push(bytes);
            }
            rows.push(cells_of_row);
        }
        units.push((252, None));
        let mut bytes = Vec::new();
        for chunk in units.chunks(8) {
            let mut codes = [0; 8];
            for (code, unit) in codes.iter_mut().zip(chunk) {
                *code = unit.0;
            }
            bytes.extend(codes);
            bytes.extend(chunk.iter().filter_map(|unit| unit.1).flatten());
        }
        (rows, bytes)
    }

    #[test]
    fn kept_parts_of_rows_are_those_of_whole_rows() {
        const CELLS: usize = 60;
        let (rows, bytes) = encoded_rows(20, CELLS);
        let metadata = Metadata {
            variables: (0..CELLS).map(number).collect(),
            ..metadata()
        };
        // Blocks that end anywhere between two units.
        let blocks: Vec<&[u8]> = bytes.chunks(8 * 37).collect();
        for (compression, data) in [(1, bytes.clone()), (2, zsav(&blocks))] {
            let source: Arc<dyn ReadSource> = Arc::new(InMemorySource::new(data));
            let header = header(compression);
            for (limit, rows) in [(usize::MAX, 20), (20, 20), (7, 7), (0, 0)] {
                let count = count_rows(source.as_ref(), &metadata, &header, limit, 2);
                assert_eq!(count.unwrap(), rows);
            }
            for kept in [
                &[][..],
                &[(0, 60)],
                &[(0, 1)],
                &[(59, 60)],
                &[(7, 8), (9, 17), (40, 41)],
                &[(1, 30), (30, 31), (58, 60)],
            ] {
                let ranges: Vec<_> = kept.iter().map(|&(a, b)| a * 8..b * 8).collect();
                let open = || CompressedRows::open(source.as_ref(), &metadata, &header, &ranges, 2);
                for (skip, ahead) in [(0, true), (1, false), (1, true), (13, true), (20, false)] {
                    let mut reader = open().unwrap();
                    assert_eq!(reader.skip_rows(skip).unwrap(), skip);
                    if ahead {
                        reader.read_ahead(Arc::clone(&source), 2).unwrap();
                    }
                    let mut out = Vec::new();
                    // More than there are.
                    assert_eq!(reader.read_rows(&mut out, 25).unwrap(), 20 - skip);
                    assert!(!reader.ended_in_row);
                    let expected: Vec<u8> = rows[skip..]
                        .iter()
                        .flat_map(|row| kept.iter().flat_map(|&(a, b)| &row[a..b]))
                        .flatten()
                        .copied()
                        .collect();
                    assert_eq!(out, expected, "{kept:?}, {skip} rows skipped");

                    // Found by one reader, and read by others, in another order.
                    let mut reader = open().unwrap();
                    reader.skip_rows(skip).unwrap();
                    let mut batches = Vec::new();
                    for n in [7, 7, 7] {
                        batches.push(reader.index_rows(n).unwrap());
                    }
                    let n_rows: Vec<usize> = batches.iter().map(|(n, _)| *n).collect();
                    let left = [
                        20 - skip,
                        13_usize.saturating_sub(skip),
                        6_usize.saturating_sub(skip),
                    ];
                    assert_eq!(n_rows, left.map(|n| n.min(7)));
                    let read = batches.into_iter().rev().map(|(n, mut rows)| {
                        let mut out = Vec::new();
                        // One row, then the others.
                        let first = rows.read_rows(&mut out, n.min(1)).unwrap();
                        assert_eq!(first + rows.read_rows(&mut out, n - first).unwrap(), n);
                        out
                    });
                    let mut read: Vec<Vec<u8>> = read.collect();
                    read.reverse();
                    assert_eq!(read.concat(), expected, "{kept:?}, {skip} rows skipped");
                }
            }
        }
    }

    #[test]
    fn codes_stand_for_values() {
        let codes: &[u8] = &[1, 251, 0, 254, 255, 0, 252, 0];
        let mut spaces_and_missing = [b' '; 16];
        // The lowest double, which is system-missing.
        spaces_and_missing[8..].copy_from_slice(&f64::MIN.to_le_bytes());
        assert_eq!(rows(&[codes], 2), [row(-99.0, 151.0), spaces_and_missing]);
    }

    #[test]
    fn rows_go_on_in_the_next_block() {
        // The codes, the first number and the second one each in their own block.
        let codes: &[u8] = &[253, 253, 101, 102, 252, 0, 0, 0];
        let blocks = [codes, &1.5f64.to_le_bytes(), &2.5f64.to_le_bytes()];
        assert_eq!(rows(&blocks, 2), [row(1.5, 2.5), row(1.0, 2.0)]);
    }

    #[test]
    fn rows_go_on_with_the_next_codes() {
        // The eighth code is the first of a row whose second is in the next eight.
        let codes = [101, 102, 0, 103, 104, 0, 0, 105, 106, 252, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            rows(&[&codes], 3),
            [row(1.0, 2.0), row(3.0, 4.0), row(5.0, 6.0)]
        );
    }
}
