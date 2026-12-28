use crate::source::{InMemorySource, LocalFileSource, ReadSource};
use crate::spss::error::Result;
use crate::spss::header::read_header;
use crate::spss::metadata::read_metadata;
use crate::spss::types::{Header, Metadata};
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;

pub struct SpssReader {
    source: Arc<dyn ReadSource>,
    header: Header,
    metadata: Metadata,
}

impl SpssReader {
    /// Open an SPSS .sav/.zsav file from a local path.
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        Self::open_source(Arc::new(LocalFileSource::new(path)))
    }

    /// Open an SPSS .sav/.zsav file already held in memory (e.g. downloaded
    /// from S3 or otherwise fetched by the caller).
    pub fn open_bytes(bytes: impl Into<Arc<[u8]>>) -> Result<Self> {
        Self::open_source(Arc::new(InMemorySource::new(bytes)))
    }

    /// Open an SPSS .sav/.zsav file from any [`ReadSource`], e.g. a
    /// caller-supplied remote-object backend.
    pub fn open_source(source: Arc<dyn ReadSource>) -> Result<Self> {
        let file = source.open_reader()?;
        // The dictionary is small (well under 1MB for 1000+ variables); a bigger buffer
        // just makes an object-store source fetch that much extra up front.
        let mut reader = BufReader::with_capacity(1 << 20, file);
        let header = read_header(&mut reader)?;
        let mut metadata = read_metadata(&mut reader, &header)?;
        // A negative count means the writer didn't know it: count the rows.
        if header.row_count < 0 {
            metadata.row_count = crate::spss::data::count_rows(&*source, &metadata, &header)?;
        }
        Ok(Self {
            source,
            header,
            metadata,
        })
    }

    /// The underlying source backing this reader. Used internally to hand
    /// each parallel worker its own independent handle.
    pub(crate) fn source(&self) -> Arc<dyn ReadSource> {
        self.source.clone()
    }

    /// Record the problems the reads of this reader work around in
    /// `diagnostics`.
    pub fn set_diagnostics(&mut self, diagnostics: std::sync::Arc<crate::Diagnostics>) {
        self.metadata.diagnostics = Some(diagnostics);
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn compression(&self) -> i32 {
        self.header.compression
    }

    pub fn endian(&self) -> crate::spss::types::Endian {
        self.header.endian
    }
}
