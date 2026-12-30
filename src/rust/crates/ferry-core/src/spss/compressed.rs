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
use flate2::read::ZlibDecoder;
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
    let compressed =
        CompressedRows::open(source.as_ref(), metadata, reader.header(), &kept, threads)?;
    let row_count = plausible_rows(rows.len(), row_len, source.byte_len()?, MAX_COMPRESSION);
    let n_jobs = rows.len().div_ceil(batch_rows.saturating_mul(threads));
    let mut groups = BatchGroups {
        input: RowGroups {
            rows: compressed,
            to_skip: rows.start,
            remaining: rows.len(),
            recorded: metadata.row_count,
            batch_rows,
            batches: threads,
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

/// The rows of a compressed file, uncompressed in groups of a few batches.
struct RowGroups {
    rows: CompressedRows,
    to_skip: usize,
    remaining: usize,
    /// The file's rows by its header.
    recorded: u64,
    batch_rows: usize,
    /// Batches in a group.
    batches: usize,
}

impl RowGroups {
    /// The rows of the next group, one buffer per batch: none at the end.
    fn next_group(&mut self) -> Result<Vec<Vec<u8>>> {
        if self.to_skip > 0 {
            let n = self.rows.skip_rows(self.to_skip)?;
            self.check_read(n, self.to_skip)?;
            self.to_skip = 0;
        }
        let mut group = Vec::with_capacity(self.batches);
        while group.len() < self.batches && self.remaining > 0 {
            let want = self.batch_rows.min(self.remaining);
            let mut rows = Vec::with_capacity(want * self.rows.kept_len);
            let n = self.rows.read_rows(&mut rows, want)?;
            self.check_read(n, want)?;
            self.remaining -= want;
            group.push(rows);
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

/// The batches of a compressed file, in groups. Its rows have to be uncompressed
/// in order, as nothing says where one starts, but can then be decoded in
/// parallel: while the batches of one group are decoded, the rows of the next
/// are uncompressed.
struct BatchGroups {
    input: RowGroups,
    decoder: RowDecoder,
    parallel: bool,
    /// The rows to decode next, which have been read ahead.
    group: Vec<Vec<u8>>,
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
        let decode = |rows: &Vec<u8>| {
            let mut batch = decoder.batch(rows.len() / decoder.row_len());
            batch.push(rows);
            batch.finish()
        };
        if !self.parallel {
            let decoded = group.iter().map(decode).collect();
            let next = input.next_group();
            self.set_next(next);
            return decoded;
        }
        let (next, decoded) = rayon::join(
            || input.next_group(),
            || group.par_iter().map(decode).collect::<ReadResult<Vec<_>>>(),
        );
        self.set_next(next);
        decoded
    }

    fn set_next(&mut self, group: Result<Vec<Vec<u8>>>) {
        match group {
            Ok(group) => self.group = group,
            Err(e) => self.failed = Some(e.into()),
        }
    }
}

/// Size of the blocks read from a bytecode-compressed .sav. A multiple of 8,
/// so blocks never split one of the format's 8-byte units.
const SAV_READ_BLOCK: usize = 8 << 20;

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
}

impl BytecodeBlocks {
    /// The next block of bytecode, or `None` at the end of the data.
    fn next_block(&mut self) -> Result<Option<Vec<u8>>> {
        match self {
            BytecodeBlocks::Sav { reader } => {
                let mut block = Vec::with_capacity(SAV_READ_BLOCK);
                (&mut *reader)
                    .take(SAV_READ_BLOCK as u64)
                    .read_to_end(&mut block)?;
                Ok((!block.is_empty()).then_some(block))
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
                Ok(pending.pop_front())
            }
        }
    }
}

/// How many times shorter zlib can make data at most.
const MAX_ZLIB_RATIO: usize = 1032;

fn inflate_zsav_block(compressed: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(size.min(MAX_ZLIB_RATIO * compressed.len()));
    // One byte more shows that the block is longer.
    ZlibDecoder::new(compressed)
        .take(size as u64 + 1)
        .read_to_end(&mut out)?;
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
    block: Vec<u8>,
    block_pos: usize,
    record_len: usize,
    /// The parts of a row, and the bytes of those that are kept.
    parts: Vec<RowPart>,
    kept_len: usize,
    done: bool,
    /// The file ended without the code that ends the data of a .sav.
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
            block: Vec::new(),
            block_pos: 0,
            record_len,
            parts: row_parts(record_len, kept),
            kept_len: kept.iter().map(Range::len).sum(),
            done: false,
            cut_off: false,
            ended_in_row: false,
        })
    }

    /// Append what is kept of up to `max_rows` rows to `out`; returns how many
    /// rows were added (fewer only at the end of the data).
    pub(crate) fn read_rows(&mut self, out: &mut Vec<u8>, max_rows: usize) -> Result<usize> {
        let mut added = 0;
        while added < max_rows {
            let start = out.len();
            out.resize(start + self.kept_len, 0);
            if !self.read_row(Some(&mut out[start..]))? {
                // Drop the partial row.
                out.truncate(start);
                break;
            }
            added += 1;
        }
        Ok(added)
    }

    /// Skip up to `max_rows` rows; returns how many there were (fewer only at
    /// the end of the data).
    pub(crate) fn skip_rows(&mut self, max_rows: usize) -> Result<usize> {
        let mut skipped = 0;
        while skipped < max_rows && self.read_row(None)? {
            skipped += 1;
        }
        Ok(skipped)
    }

    /// Write what is kept of the next row to `out`, or skip the row if there
    /// is none. `false` if the data ends before the end of a row.
    fn read_row(&mut self, mut out: Option<&mut [u8]>) -> Result<bool> {
        if self.done {
            return Ok(false);
        }
        let whole_row = [RowPart {
            len: self.record_len,
            kept: false,
        }];
        let parts = match out {
            Some(_) => &self.parts[..],
            None => &whole_row[..],
        };
        // Bytes of the row that are done, and of `out` that are written.
        let (mut row_pos, mut out_pos) = (0, 0);
        for part in parts {
            let mut part_pos = 0;
            loop {
                let (input, input_pos) = (&self.block[..], &mut self.block_pos);
                let status = match &mut out {
                    Some(out) if part.kept => {
                        let out = &mut out[out_pos..out_pos + part.len];
                        self.stream.decompress(input, input_pos, out, &mut part_pos)
                    }
                    _ => self.stream.skip(input, input_pos, part.len, &mut part_pos),
                };
                match status {
                    StreamStatus::Finished => break,
                    StreamStatus::NeedData => match self.blocks.next_block()? {
                        Some(block) => {
                            self.block = block;
                            self.block_pos = 0;
                        }
                        None => {
                            self.done = true;
                            self.cut_off = matches!(self.blocks, BytecodeBlocks::Sav { .. });
                            // With a code whose value is missing, the row has begun too.
                            self.ended_in_row = row_pos + part_pos > 0
                                || self.block_pos < self.block.len()
                                || self.stream.control_i < 8;
                            return Ok(false);
                        }
                    },
                    StreamStatus::FinishedAll => {
                        self.done = true;
                        self.ended_in_row = row_pos + part_pos > 0;
                        return Ok(false);
                    }
                }
            }
            row_pos += part.len;
            if part.kept {
                out_pos += part.len;
            }
        }
        Ok(true)
    }
}

/// Some bytes of a row, a multiple of 8, and whether they are kept.
#[derive(Debug, Clone, PartialEq)]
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
    /// The input ends before the part of the row does.
    NeedData,
    /// The part of the row is done.
    Finished,
    /// The data ends here.
    FinishedAll,
}

struct SavRowStream {
    control_chunk: [u8; 8],
    control_i: usize,
    missing_bytes: [u8; 8],
    bias: f64,
    endian: Endian,
}

impl SavRowStream {
    fn new(endian: Endian, bias: f64) -> Self {
        let missing_bytes = match endian {
            Endian::Little => SAV_MISSING_DOUBLE.to_le_bytes(),
            Endian::Big => SAV_MISSING_DOUBLE.to_be_bytes(),
        };
        Self {
            control_chunk: [0u8; 8],
            control_i: 8,
            missing_bytes,
            bias,
            endian,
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

    /// Go over `len` bytes of a row, of which `done` are, without writing them.
    fn skip(
        &mut self,
        input: &[u8],
        input_offset: &mut usize,
        len: usize,
        done: &mut usize,
    ) -> StreamStatus {
        loop {
            if *done >= len {
                return StreamStatus::Finished;
            }
            if !self.read_codes(input, input_offset) {
                return StreamStatus::NeedData;
            }

            // Usually, each of 8 codes is a value: skip them at once.
            if self.control_i == 0 && len - *done >= 64 {
                let codes = &self.control_chunk;
                let values = codes.iter().all(|&code| code != 0 && code != 252);
                let stored = 8 * codes.iter().filter(|&&code| code == 253).count();
                if values && *input_offset + stored <= input.len() {
                    *input_offset += stored;
                    *done += 64;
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

    /// Write a part of a row to `out`, of which `out_offset` bytes are.
    fn decompress(
        &mut self,
        input: &[u8],
        input_offset: &mut usize,
        out: &mut [u8],
        out_offset: &mut usize,
    ) -> StreamStatus {
        loop {
            if *out_offset >= out.len() {
                return StreamStatus::Finished;
            }
            if !self.read_codes(input, input_offset) {
                return StreamStatus::NeedData;
            }

            while self.control_i < 8 {
                let code = self.control_chunk[self.control_i];
                self.control_i += 1;
                match code {
                    0 => {}
                    252 => return StreamStatus::FinishedAll,
                    253 => {
                        if *input_offset + 8 > input.len() {
                            self.control_i -= 1;
                            return StreamStatus::NeedData;
                        }
                        out[*out_offset..*out_offset + 8]
                            .copy_from_slice(&input[*input_offset..*input_offset + 8]);
                        *input_offset += 8;
                        *out_offset += 8;
                    }
                    254 => {
                        out[*out_offset..*out_offset + 8].fill(b' ');
                        *out_offset += 8;
                    }
                    255 => {
                        out[*out_offset..*out_offset + 8].copy_from_slice(&self.missing_bytes);
                        *out_offset += 8;
                    }
                    v => {
                        let fp = (v as f64) - self.bias;
                        let bytes = match self.endian {
                            Endian::Little => fp.to_le_bytes(),
                            Endian::Big => fp.to_be_bytes(),
                        };
                        out[*out_offset..*out_offset + 8].copy_from_slice(&bytes);
                        *out_offset += 8;
                    }
                }

                if *out_offset >= out.len() {
                    return StreamStatus::Finished;
                }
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
        count_rows(&source, &metadata(), &header(compression))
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
            let source = InMemorySource::new(data);
            let header = header(compression);
            assert_eq!(count_rows(&source, &metadata, &header).unwrap(), 20);
            for kept in [
                &[][..],
                &[(0, 60)],
                &[(0, 1)],
                &[(59, 60)],
                &[(7, 8), (9, 17), (40, 41)],
                &[(1, 30), (30, 31), (58, 60)],
            ] {
                let ranges: Vec<_> = kept.iter().map(|&(a, b)| a * 8..b * 8).collect();
                let open = || CompressedRows::open(&source, &metadata, &header, &ranges, 2);
                for skip in [0, 1, 13, 20] {
                    let mut reader = open().unwrap();
                    assert_eq!(reader.skip_rows(skip).unwrap(), skip);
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
