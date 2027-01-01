use crate::encoding::TextEncoding;
use crate::source::ReadSource;
use crate::spss::data::count_rows;
use crate::spss::error::Result;
use crate::spss::header::read_header;
use crate::spss::metadata::read_metadata;
use crate::spss::types::{Header, Metadata};
use std::io::BufReader;
use std::sync::Arc;

pub struct SpssReader {
    source: Arc<dyn ReadSource>,
    header: Header,
    metadata: Metadata,
}

impl SpssReader {
    /// `encoding` is that of the file's text, if not the one it says.
    pub fn open(source: Arc<dyn ReadSource>, encoding: Option<TextEncoding>) -> Result<Self> {
        let file = source.open_reader()?;
        // The dictionary is small: well under 1MB for 1000+ variables.
        let mut reader = BufReader::with_capacity(1 << 20, file);
        let header = read_header(&mut reader)?;
        let metadata = read_metadata(&mut reader, &header, encoding)?;
        Ok(Self {
            source,
            header,
            metadata,
        })
    }

    /// If the header doesn't record the number of rows, which a negative one
    /// says, count them, but no more than `limit`: all of the data up to there
    /// has to be gone over. Until then it is 0.
    pub fn count_rows(&mut self, limit: usize, threads: usize) -> Result<()> {
        if self.header.row_count < 0 {
            let (source, metadata) = (self.source.as_ref(), &self.metadata);
            self.metadata.row_count = count_rows(source, metadata, &self.header, limit, threads)?;
        }
        Ok(())
    }

    /// The underlying source backing this reader. Used internally to hand
    /// each parallel worker its own independent handle.
    pub(crate) fn source(&self) -> Arc<dyn ReadSource> {
        self.source.clone()
    }

    /// Record the problems the reads of this reader work around in
    /// `diagnostics`, starting with that opening the file did.
    pub fn set_diagnostics(&mut self, diagnostics: std::sync::Arc<crate::Diagnostics>) {
        if let Some(kind) = self.metadata.unsupported_encoding.clone() {
            diagnostics.add(kind, 1);
        }
        self.metadata.diagnostics = Some(diagnostics);
    }

    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    pub fn header(&self) -> &Header {
        &self.header
    }
}
