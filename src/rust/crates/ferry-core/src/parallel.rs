//! Shared scheduler for the parallel readers.
//!
//! A read is split into numbered jobs (a row range or page range each). Jobs
//! run on rayon's global pool instead of a private pool per read, so the number
//! of decode threads stays bounded no matter how many reads run at once. Their
//! batches come out in job order.
//!
//! Rules that keep this safe on a shared pool:
//! - A job never blocks: it decodes its range and pushes the result into an
//!   unbounded channel. Backpressure comes from the consumer, which only
//!   submits a new job when fewer than `window` jobs are outstanding
//!   (submitted but not yet handed out). That also caps the reorder buffer.
//! - When the consumer itself runs on a pool thread, it helps run queued pool
//!   work while it waits instead of parking that thread.
//! - Dropping the iterator makes the remaining jobs skip their work, and waits
//!   for those that are running: no thread works on a read that has returned.

use crate::error::{ReadError, ReadResult};
use crate::output::{Batches, RowDecoder};
use crate::source::{ReadSource, plausible_rows};
use arrow_array::RecordBatch;
use std::collections::{BTreeMap, VecDeque};
use std::io::SeekFrom;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::Duration;

/// Decodes job `i` into zero or more batches (or what a reader makes of them),
/// in file order.
pub(crate) type BatchJob<T = RecordBatch> = dyn Fn(usize) -> ReadResult<Vec<T>> + Send + Sync;

type JobResult<T> = (usize, ReadResult<Vec<T>>);

pub(crate) struct ParallelBatches<T: Send + 'static = RecordBatch> {
    job: Arc<BatchJob<T>>,
    n_jobs: usize,
    max_running: usize,
    window: usize,
    next_submit: usize,
    /// Index of the next job to hand out.
    next_yield: usize,
    running: usize,
    /// Submitted but not yet handed out (running + finished and buffered).
    outstanding: usize,
    /// Finished jobs keyed by index.
    done: BTreeMap<usize, ReadResult<Vec<T>>>,
    current: VecDeque<T>,
    tx: Sender<JobResult<T>>,
    rx: Receiver<JobResult<T>>,
    cancelled: Arc<AtomicBool>,
    finished: bool,
}

impl<T: Send + 'static> ParallelBatches<T> {
    /// Run `n_jobs` jobs with at most `max_running` executing at once.
    pub(crate) fn new(n_jobs: usize, max_running: usize, job: Arc<BatchJob<T>>) -> Self {
        let max_running = max_running.max(1);
        let (tx, rx) = channel();
        Self {
            job,
            n_jobs,
            max_running,
            window: max_running * 2,
            next_submit: 0,
            next_yield: 0,
            running: 0,
            outstanding: 0,
            done: BTreeMap::new(),
            current: VecDeque::new(),
            tx,
            rx,
            cancelled: Arc::new(AtomicBool::new(false)),
            finished: false,
        }
    }

    fn fill(&mut self) {
        while self.next_submit < self.n_jobs
            && self.running < self.max_running
            && self.outstanding < self.window
        {
            let idx = self.next_submit;
            self.next_submit += 1;
            self.running += 1;
            self.outstanding += 1;
            let job = Arc::clone(&self.job);
            let tx = self.tx.clone();
            let cancelled = Arc::clone(&self.cancelled);
            rayon::spawn(move || {
                if cancelled.load(Ordering::Relaxed) {
                    drop(job);
                    let _ = tx.send((idx, Ok(Vec::new())));
                    return;
                }
                // A panic escaping a rayon spawn aborts the process, and a job that
                // never reports back would leave the consumer waiting forever.
                let result = catch_unwind(AssertUnwindSafe(|| job(idx))).unwrap_or_else(|p| {
                    let msg = p
                        .downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| p.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "unknown panic".to_string());
                    Err(ReadError::Bug(format!(
                        "parallel read worker panicked: {msg}"
                    )))
                });
                // Before the caller, who might be waiting to return: what the
                // job holds could still have jobs of its own.
                drop(job);
                let _ = tx.send((idx, result));
            });
        }
    }

    fn accept(&mut self, (idx, result): JobResult<T>) {
        self.running -= 1;
        self.done.insert(idx, result);
    }

    fn take_ready(&mut self) -> Option<ReadResult<Vec<T>>> {
        let result = self.done.remove(&self.next_yield)?;
        self.next_yield += 1;
        self.outstanding -= 1;
        Some(result)
    }

    fn wait(&mut self) -> JobResult<T> {
        if rayon::current_thread_index().is_none() {
            return match self.rx.recv() {
                Ok(msg) => msg,
                Err(_) => unreachable!("scheduler keeps a sender alive"),
            };
        }
        // On a pool thread: run other queued work (possibly our own jobs) while waiting.
        loop {
            match self.rx.try_recv() {
                Ok(msg) => return msg,
                Err(TryRecvError::Empty) => match rayon::yield_now() {
                    Some(rayon::Yield::Executed) => {}
                    _ => match self.rx.recv_timeout(Duration::from_micros(200)) {
                        Ok(msg) => return msg,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => {
                            unreachable!("scheduler keeps a sender alive")
                        }
                    },
                },
                Err(TryRecvError::Disconnected) => unreachable!("scheduler keeps a sender alive"),
            }
        }
    }
}

impl<T: Send + 'static> Iterator for ParallelBatches<T> {
    type Item = ReadResult<T>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(batch) = self.current.pop_front() {
                return Some(Ok(batch));
            }
            if self.finished {
                return None;
            }
            while let Ok(msg) = self.rx.try_recv() {
                self.accept(msg);
            }
            if let Some(result) = self.take_ready() {
                // Queue the next job before handing this batch to the caller.
                self.fill();
                match result {
                    Ok(batches) => {
                        self.current = batches.into();
                        continue;
                    }
                    Err(e) => {
                        self.finished = true;
                        self.cancelled.store(true, Ordering::Relaxed);
                        return Some(Err(e));
                    }
                }
            }
            if self.outstanding == 0 && self.next_submit >= self.n_jobs {
                self.finished = true;
                return None;
            }
            self.fill();
            let msg = self.wait();
            self.accept(msg);
        }
    }
}

impl<T: Send + 'static> Drop for ParallelBatches<T> {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        while self.running > 0 {
            let message = self.wait();
            self.accept(message);
        }
    }
}

/// Reads with fewer rows than this aren't worth splitting between threads.
pub(crate) const MIN_PARALLEL_ROWS: usize = 1000;

/// The threads a read uses: what it asks for, else one per physical core, at
/// most rayon's.
pub(crate) fn thread_count(threads: Option<usize>) -> usize {
    threads
        .unwrap_or_else(num_cpus::get_physical)
        .clamp(1, rayon::current_num_threads())
}

/// The batches of `n_jobs` jobs, run by `threads` threads: with one, each job
/// runs in the caller's when its batches are asked for.
pub(crate) fn job_batches<T: Send + 'static>(
    n_jobs: usize,
    threads: usize,
    job: Arc<BatchJob<T>>,
) -> Box<dyn Iterator<Item = ReadResult<T>> + Send> {
    if threads > 1 && n_jobs > 1 {
        return Box::new(ParallelBatches::new(n_jobs, threads, job));
    }
    Box::new((0..n_jobs).flat_map(move |i| match job(i) {
        Ok(batches) => batches.into_iter().map(Ok).collect(),
        Err(e) => vec![Err(e)],
    }))
}

/// The rows of a file whose rows are all stored one after another, in
/// `decoder.row_len()` bytes each, from `data_start`.
pub(crate) struct FixedRows {
    pub(crate) source: Arc<dyn ReadSource>,
    pub(crate) data_start: u64,
    pub(crate) decoder: RowDecoder,
}

impl FixedRows {
    /// Decode the rows `rows` in batches of `batch_rows`.
    pub(crate) fn batches(self, rows: Range<usize>, batch_rows: usize, threads: usize) -> Batches {
        let schema = self.decoder.schema();
        let row_len = self.decoder.row_len();
        if rows.is_empty() || row_len == 0 {
            return Batches::empty(schema);
        }
        // If the length of the file isn't known, reading it says why.
        let file_len = self.source.byte_len().unwrap_or(0);
        let row_count = plausible_rows(rows.len(), row_len, file_len, 1);
        let threads = if rows.len() < MIN_PARALLEL_ROWS {
            1
        } else {
            threads
        };
        let batch_rows = batch_rows.max(1);
        let n_jobs = rows.len().div_ceil(batch_rows);
        let job: Arc<BatchJob> = Arc::new(move |i| {
            let start = rows.start + i * batch_rows;
            let end = (start + batch_rows).min(rows.end);
            Ok(vec![self.read(start..end)?])
        });
        Batches::new(schema, row_count, job_batches(n_jobs, threads, job))
    }

    fn read(&self, rows: Range<usize>) -> ReadResult<RecordBatch> {
        let row_len = self.decoder.row_len();
        let mut reader = self.source.open_reader()?;
        reader.seek(SeekFrom::Start(
            self.data_start + rows.start as u64 * row_len as u64,
        ))?;
        let block_rows = self.decoder.block_rows().clamp(1, rows.len());
        let mut block = vec![0u8; block_rows * row_len];
        let mut batch = self.decoder.batch(rows.len());
        while batch.rows() < rows.len() {
            let n = block_rows.min(rows.len() - batch.rows());
            let block = &mut block[..n * row_len];
            reader.read_exact(block)?;
            batch.push(block);
        }
        batch.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::{OutputColumn, test_utils};
    use crate::source::InMemorySource;
    use arrow_array::UInt32Array;
    use arrow_array::cast::AsArray;
    use arrow_array::types::{UInt8Type, UInt32Type};
    use std::sync::atomic::AtomicUsize;
    use std::time::Duration;

    fn batch(i: usize) -> RecordBatch {
        let values: arrow_array::ArrayRef = Arc::new(UInt32Array::from(vec![i as u32]));
        RecordBatch::try_from_iter([("i", values)]).unwrap()
    }

    fn values(iter: ParallelBatches) -> Vec<u32> {
        iter.map(|batch| {
            batch
                .unwrap()
                .column(0)
                .as_primitive::<UInt32Type>()
                .value(0)
        })
        .collect()
    }

    #[test]
    fn no_more_threads_than_the_pool_has() {
        let pool = rayon::current_num_threads();
        assert_eq!(thread_count(Some(1)), 1);
        assert_eq!(thread_count(Some(usize::MAX)), pool);
        assert!((1..=pool).contains(&thread_count(None)));
    }

    #[test]
    fn ordered_yields_in_job_order() {
        // Later jobs finish first.
        let job: Arc<BatchJob> = Arc::new(|i| {
            std::thread::sleep(Duration::from_micros(((50 - i) * 100) as u64));
            Ok(vec![batch(i)])
        });
        let got = values(ParallelBatches::new(50, 4, job));
        assert_eq!(got, (0..50).collect::<Vec<u32>>());
    }

    #[test]
    fn empty_jobs_and_multi_batch_jobs() {
        let job: Arc<BatchJob> = Arc::new(|i| Ok((0..i % 3).map(|_| batch(i)).collect()));
        let got = values(ParallelBatches::new(9, 3, job));
        assert_eq!(got, vec![1, 2, 2, 4, 5, 5, 7, 8, 8]);
    }

    #[test]
    fn bounded_outstanding_jobs() {
        let started = Arc::new(AtomicUsize::new(0));
        let s = Arc::clone(&started);
        let job: Arc<BatchJob> = Arc::new(move |i| {
            s.fetch_add(1, Ordering::SeqCst);
            Ok(vec![batch(i)])
        });
        let mut iter = ParallelBatches::new(1000, 4, job);
        iter.next().unwrap().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        // At most `window` (2 × max_running) jobs submitted ahead of the consumer.
        assert!(started.load(Ordering::SeqCst) <= 9);
    }

    #[test]
    fn no_job_runs_after_a_drop() {
        let ended = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(AtomicUsize::new(0));
        let (s, e) = (Arc::clone(&started), Arc::clone(&ended));
        let job: Arc<BatchJob> = Arc::new(move |i| {
            s.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(if i == 0 { 0 } else { 30 }));
            e.fetch_add(1, Ordering::SeqCst);
            Ok(vec![batch(i)])
        });
        let mut iter = ParallelBatches::new(100, 4, job);
        iter.next().unwrap().unwrap();
        drop(iter);
        let started = started.load(Ordering::SeqCst);
        assert_eq!(ended.load(Ordering::SeqCst), started);
        assert!(started < 100);
    }

    #[test]
    fn error_stops_iteration() {
        let job: Arc<BatchJob> = Arc::new(|i| {
            if i == 3 {
                Err(ReadError::Bug("boom".to_string()))
            } else {
                Ok(vec![batch(i)])
            }
        });
        let results: Vec<_> = ParallelBatches::new(10, 2, job).collect();
        assert_eq!(results.len(), 4);
        assert!(results[3].is_err());
    }

    #[test]
    fn panic_becomes_error() {
        let job: Arc<BatchJob> = Arc::new(|i| {
            if i == 1 {
                panic!("bad page");
            }
            Ok(vec![batch(i)])
        });
        let results: Vec<_> = ParallelBatches::new(4, 2, job).collect();
        let err = results.into_iter().find_map(|r| r.err()).expect("an error");
        assert!(err.to_string().contains("bad page"));
    }

    #[test]
    fn consumer_on_pool_thread_does_not_deadlock() {
        // Every pool thread is a consumer; their jobs need those same threads.
        let n = rayon::current_num_threads() + 2;
        let totals: Vec<usize> = rayon::scope(|_| {
            use rayon::prelude::*;
            (0..n)
                .into_par_iter()
                .map(|_| {
                    let job: Arc<BatchJob> = Arc::new(|i| Ok(vec![batch(i)]));
                    ParallelBatches::new(20, 4, job).count()
                })
                .collect()
        });
        assert!(totals.iter().all(|&t| t == 20));
    }

    /// Rows of 2 bytes, after 3 bytes of header: the row's number, and 7.
    fn fixed_rows(n: u8) -> FixedRows {
        let mut bytes = vec![0xff; 3];
        bytes.extend((0..n).flat_map(|i| [i, 7]));
        let column = |name, i| OutputColumn::values::<UInt8Type>(name, i..i + 1, |b| Some(b[0]));
        FixedRows {
            source: Arc::new(InMemorySource::new(bytes)),
            data_start: 3,
            decoder: RowDecoder::new(vec![column("i", 0), column("seven", 1)], 2),
        }
    }

    #[test]
    fn fixed_rows_are_the_rows_asked_for() {
        let whole = test_utils::rows(fixed_rows(100).batches(0..100, 100, 1));
        assert_eq!(whole.len(), 100);
        for batch_rows in [1, 7, 60] {
            let rows = test_utils::rows(fixed_rows(100).batches(20..90, batch_rows, 1));
            assert_eq!(rows, whole[20..90], "batches of {batch_rows}");
        }
    }

    #[test]
    fn fixed_rows_the_file_has_no_bytes_for_are_not_counted() {
        assert_eq!(fixed_rows(10).batches(2..10, 5, 1).row_count(), Some(8));
        assert_eq!(fixed_rows(10).batches(0..1000, 5, 1).row_count(), None);
    }

    #[test]
    fn fixed_rows_past_the_end_of_the_file_are_an_error() {
        let mut batches = fixed_rows(10).batches(0..11, 5, 1);
        assert_eq!(batches.by_ref().take(2).filter(Result::is_ok).count(), 2);
        assert!(matches!(batches.next(), Some(Err(ReadError::Io(_)))));
    }
}
