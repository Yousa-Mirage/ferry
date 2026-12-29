//! Where the bytes of a file come from.
//!
//! The parsers read from anything that is [`ReadSeek`], and get it from a
//! [`ReadSource`]: a [`LocalFileSource`], or one whose reads the caller can end.

use std::io::{Read, Seek};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Arc;

/// What a [`ReadSource`] opens.
pub trait ReadSeek: Read + Seek + Send {}
impl<T: Read + Seek + Send> ReadSeek for T {}

/// A file that can be opened any number of times, as each thread of a read
/// needs a reader of its own, with a position of its own.
pub trait ReadSource: Send + Sync + 'static {
    fn open_reader(&self) -> std::io::Result<Box<dyn ReadSeek>>;

    /// The length of the file.
    fn byte_len(&self) -> std::io::Result<u64>;
}

/// Why a file couldn't be read, for its user.
pub(crate) fn reason(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::UnexpectedEof => {
            "the file ends too early; it may be truncated or damaged".to_string()
        }
        _ => format!("IO error: {error}"),
    }
}

/// The next `n` bytes of `reader`. A length that a file records may be damaged:
/// this only allocates what the file has bytes for, where a buffer of `n` bytes
/// could be too large to allocate, which aborts the whole process.
pub(crate) fn read_bytes(reader: &mut impl Read, n: usize) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(capacity(n));
    reader.by_ref().take(n as u64).read_to_end(&mut bytes)?;
    if bytes.len() < n {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(bytes)
}

/// The capacity to give a collection that a file says will hold `n` elements,
/// if that is what it says: see [`read_bytes`].
pub(crate) fn capacity(n: usize) -> usize {
    n.min(1 << 16)
}

/// `rows`, if a file of `file_len` bytes can hold that many rows of `row_len`
/// bytes, compressed at most `ratio` to 1: see [`crate::Batches::row_count`].
pub(crate) fn plausible_rows(
    rows: usize,
    row_len: usize,
    file_len: u64,
    ratio: u64,
) -> Option<usize> {
    let data_len = (rows as u64).saturating_mul(row_len as u64);
    (data_len <= file_len.saturating_mul(ratio)).then_some(rows)
}

/// The most that the data of a file is taken to be compressed, on average.
/// zlib and SAS's methods can do more, for data that is all the same.
pub(crate) const MAX_COMPRESSION: u64 = 64;

/// A file on disk.
#[derive(Debug, Clone)]
pub struct LocalFileSource(PathBuf);

impl LocalFileSource {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self(path.as_ref().to_path_buf())
    }
}

impl ReadSource for LocalFileSource {
    fn open_reader(&self) -> std::io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(std::fs::File::open(&self.0)?))
    }

    fn byte_len(&self) -> std::io::Result<u64> {
        Ok(std::fs::metadata(&self.0)?.len())
    }
}

/// A file in memory, as tests make them.
#[cfg(test)]
pub(crate) struct InMemorySource(Arc<[u8]>);

#[cfg(test)]
impl InMemorySource {
    pub(crate) fn new(bytes: impl Into<Arc<[u8]>>) -> Self {
        Self(bytes.into())
    }
}

#[cfg(test)]
impl ReadSource for InMemorySource {
    fn open_reader(&self) -> std::io::Result<Box<dyn ReadSeek>> {
        Ok(Box::new(std::io::Cursor::new(Arc::clone(&self.0))))
    }

    fn byte_len(&self) -> std::io::Result<u64> {
        Ok(self.0.len() as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn read_bytes_reads_as_many_bytes_as_asked() {
        let mut reader = Cursor::new(vec![7u8; 100_000]);
        assert_eq!(read_bytes(&mut reader, 0).unwrap(), []);
        assert_eq!(read_bytes(&mut reader, 99_999).unwrap(), [7; 99_999]);
        let error = read_bytes(&mut reader, usize::MAX).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::UnexpectedEof);
    }
}
