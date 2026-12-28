use crate::data::DataReader;
use crate::error::Result;
use crate::header::{check_header, read_header};
use crate::page::PageReader;
use crate::sas::metadata::read_metadata;
use crate::source::{InMemorySource, LocalFileSource, ReadSeek, ReadSource};
use crate::types::{Compression, Endian, Format, Header, Metadata};
use crate::Diagnostics;
use std::io::{BufReader, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

/// Main reader for SAS7BDAT files
pub struct Sas7bdatReader {
    source: Arc<dyn ReadSource>,
    header: Header,
    metadata: Arc<Metadata>,
    diagnostics: Option<Arc<Diagnostics>>,
    endian: Endian,
    format: Format,
}

impl Sas7bdatReader {
    /// Open a SAS7BDAT file from a local path.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_source(Arc::new(LocalFileSource::new(path)))
    }

    /// Open a SAS7BDAT file already held in memory (e.g. downloaded from S3
    /// or otherwise fetched by the caller).
    pub fn open_bytes(bytes: impl Into<Arc<[u8]>>) -> Result<Self> {
        Self::open_source(Arc::new(InMemorySource::new(bytes)))
    }

    /// Open a SAS7BDAT file from any [`ReadSource`], e.g. a caller-supplied
    /// remote-object backend.
    pub fn open_source(source: Arc<dyn ReadSource>) -> Result<Self> {
        let mut file = source.open_reader()?;

        let (endian, format) = check_header(&mut file)?;
        let header = read_header(&mut file, endian, format)?;

        let metadata = read_metadata(source.as_ref(), &header, endian, format)?;

        Ok(Self {
            source,
            header,
            metadata: Arc::new(metadata),
            diagnostics: None,
            endian,
            format,
        })
    }

    /// The underlying source backing this reader. Used internally to hand
    /// each parallel worker its own independent handle.
    pub(crate) fn source(&self) -> Arc<dyn ReadSource> {
        self.source.clone()
    }

    pub fn metadata(&self) -> &Arc<Metadata> {
        &self.metadata
    }

    /// Record the problems the reads of this reader work around in
    /// `diagnostics`, starting with those opening the file did.
    pub fn set_diagnostics(&mut self, diagnostics: Arc<Diagnostics>) {
        diagnostics.merge(self.metadata.opened.clone());
        self.diagnostics = Some(diagnostics);
    }
    pub(crate) fn diagnostics(&self) -> Option<&Arc<Diagnostics>> {
        self.diagnostics.as_ref()
    }
    pub fn header(&self) -> &Header {
        &self.header
    }
    pub fn endian(&self) -> Endian {
        self.endian
    }
    pub fn format(&self) -> Format {
        self.format
    }
}

/// Create a DataReader seeked to `page_number` and limited to `page_count` data-bearing pages.
/// The reader does NOT call skip_rows — it relies purely on the page budget for stopping.
pub(crate) fn data_reader_at_page_range(
    source: &dyn ReadSource,
    header: &Header,
    metadata: &Arc<Metadata>,
    endian: Endian,
    format: Format,
    page_number: usize,
    page_count: usize,
    diagnostics: Option<Arc<Diagnostics>>,
) -> Result<DataReader<BufReader<Box<dyn ReadSeek>>>> {
    let byte_offset = header.header_length as u64 + page_number as u64 * header.page_length as u64;
    let mut file = BufReader::new(source.open_reader()?);
    file.seek(SeekFrom::Start(byte_offset))?;
    let page_reader = PageReader::new(file, header.clone(), endian, format);
    let mut data_reader = DataReader::new(page_reader, Arc::clone(metadata), diagnostics)?;
    // DataReader::new() consumes at least one physical page, but may consume more if the
    // first page(s) of this worker's range are non-data-bearing (e.g. AMD pages, pure-metadata
    // META pages).  Using the actual count prevents the worker from reading into the next
    // worker's range when construction skipped over one or more non-data pages.
    let consumed = data_reader.physical_pages_consumed();
    if consumed > page_count {
        // Construction skipped non-data pages past the end of this range before the
        // budget was set; the page it stopped on belongs to the next range.
        data_reader.discard_current_page();
    }
    data_reader.set_max_physical_pages(page_count.saturating_sub(consumed));
    if metadata.compression == Compression::None {
        // The physical budget alone keeps the reader inside its range (a non-data page in
        // the range would otherwise let the data-page budget run into the next range).
        // The data-page budget is what lifts the `row_count` guard for uncompressed reads.
        data_reader.set_max_pages(page_count.saturating_sub(1));
    }
    Ok(data_reader)
}
