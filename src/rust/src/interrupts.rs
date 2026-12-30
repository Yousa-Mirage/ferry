//! Ending a read when the user interrupts R (Ctrl+C or Esc).
//!
//! R has to be asked whether there is an interrupt, which only its main thread
//! may do. It asks between batches and, as that thread can also have to read
//! much of a file by itself, whenever it reads from the file. After an
//! interrupt, reading from the file fails on every thread.

use std::ffi::c_void;
use std::io::{self, Read, Seek, SeekFrom};
use std::ptr::null_mut;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use std::thread::{self, ThreadId};
use std::time::Instant;

use ferry_core::{LocalFileSource, ReadSeek, ReadSource};
use savvy_ffi::R_NilValue;

use crate::error::Failure;

/// The least time from one question to the next, in milliseconds.
const INTERVAL: u64 = 100;

unsafe extern "C" {
    fn R_CheckUserInterrupt();
}

pub struct Interrupts {
    main_thread: ThreadId,
    started: Instant,
    /// When R was last asked, in milliseconds since `started`.
    asked: AtomicU64,
    /// What R needs to go on with the interrupt, once there is one.
    token: AtomicPtr<c_void>,
}

impl Interrupts {
    /// For a read that starts now, on R's main thread.
    pub fn new() -> Self {
        Self {
            main_thread: thread::current().id(),
            started: Instant::now(),
            asked: AtomicU64::new(0),
            token: AtomicPtr::new(null_mut()),
        }
    }

    /// Error if the user has interrupted the read.
    pub fn check(&self) -> io::Result<()> {
        if !self.happened() && thread::current().id() == self.main_thread {
            let now = self.started.elapsed().as_millis() as u64;
            if now - self.asked.load(Ordering::Relaxed) >= INTERVAL {
                self.asked.store(now, Ordering::Relaxed);
                self.ask();
            }
        }
        if self.happened() {
            // Not `ErrorKind::Interrupted`, after which reads are tried again.
            return Err(io::Error::other("interrupted"));
        }
        Ok(())
    }

    fn happened(&self) -> bool {
        !self.token.load(Ordering::Relaxed).is_null()
    }

    fn ask(&self) {
        // SAFETY: This is R's main thread. An interrupt jumps out of the
        // closure, which owns nothing.
        let answer = unsafe {
            savvy::unwind_protect(|| {
                R_CheckUserInterrupt();
                R_NilValue
            })
        };
        if let Err(savvy::Error::Aborted(token)) = answer {
            self.token.store(token.cast(), Ordering::Relaxed);
        }
    }

    /// `result`, of the read, or what makes R go on with the interrupt if there
    /// was one.
    pub fn or<T>(&self, result: Result<T, Failure>) -> Result<T, Failure> {
        if self.happened() {
            let token = self.token.load(Ordering::Relaxed);
            return Err(Failure::R(savvy::Error::Aborted(token.cast())));
        }
        result
    }
}

/// A file that can't be read from after an interrupt.
pub struct InterruptibleFile {
    file: LocalFileSource,
    interrupts: Arc<Interrupts>,
}

impl InterruptibleFile {
    pub fn new(path: &str, interrupts: &Arc<Interrupts>) -> Self {
        Self {
            file: LocalFileSource::new(path),
            interrupts: Arc::clone(interrupts),
        }
    }
}

impl ReadSource for InterruptibleFile {
    fn open_reader(&self) -> io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(Reader {
            file: self.file.open_reader()?,
            interrupts: Arc::clone(&self.interrupts),
        }))
    }

    fn byte_len(&self) -> io::Result<u64> {
        self.file.byte_len()
    }
}

struct Reader {
    file: Box<dyn ReadSeek>,
    interrupts: Arc<Interrupts>,
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.interrupts.check()?;
        self.file.read(buf)
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}
