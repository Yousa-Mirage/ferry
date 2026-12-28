use crate::source::{InMemorySource, LocalFileSource, ReadSource};
use crate::stata::error::Result;
use crate::stata::header::read_header;
use crate::stata::metadata::{label_codes, read_metadata};
use crate::stata::types::{Header, Metadata};
use crate::stata::value::missing_rules;
use crate::variables::VariableMetadata;
use std::path::Path;
use std::sync::Arc;

/// Main reader for Stata .dta files
pub struct StataReader {
    source: Arc<dyn ReadSource>,
    header: Header,
    metadata: Metadata,
}

impl StataReader {
    /// Open a Stata .dta file from a local path.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_source(Arc::new(LocalFileSource::new(path)))
    }

    /// Open a Stata .dta file already held in memory (e.g. downloaded from
    /// S3 or otherwise fetched by the caller).
    pub fn open_bytes(bytes: impl Into<Arc<[u8]>>) -> Result<Self> {
        Self::open_source(Arc::new(InMemorySource::new(bytes)))
    }

    /// Open a Stata .dta file from any [`ReadSource`], e.g. a caller-supplied
    /// remote-object backend.
    pub fn open_source(source: Arc<dyn ReadSource>) -> Result<Self> {
        Self::open_source_with_encoding(source, None)
    }

    /// Open a Stata .dta file from a local path, decoding its text with
    /// `encoding` instead of the format's default (UTF-8 from format 118,
    /// else Windows-1252) if given.
    pub fn open_with_encoding(
        path: impl AsRef<Path>,
        encoding: Option<&'static encoding_rs::Encoding>,
    ) -> Result<Self> {
        Self::open_source_with_encoding(Arc::new(LocalFileSource::new(path)), encoding)
    }

    /// [`Self::open_source`] with an explicit text encoding, as for
    /// [`Self::open_with_encoding`].
    pub fn open_source_with_encoding(
        source: Arc<dyn ReadSource>,
        encoding: Option<&'static encoding_rs::Encoding>,
    ) -> Result<Self> {
        let mut file = source.open_reader()?;

        let header = read_header(&mut file)?;
        let metadata = read_metadata(&mut file, &header, encoding)?;

        Ok(Self {
            source,
            header,
            metadata,
        })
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

    /// The variables as users see them. Their value labels are only put in this
    /// form here: a read of the data doesn't need them so, and many variables
    /// may share a large set.
    pub(crate) fn variables(&self) -> Vec<VariableMetadata> {
        let rules = missing_rules(self.header.version);
        let mut table = self.metadata.table.clone();
        for (variable, stored) in table.iter_mut().zip(&self.metadata.variables) {
            let set = stored.value_label_name.as_ref();
            if let Some(labels) = set.and_then(|name| self.metadata.value_labels.get(name)) {
                variable.value_labels = label_codes(labels, rules);
            }
        }
        table
    }

    /// The underlying source backing this reader. Used internally to hand
    /// each parallel worker its own independent handle.
    pub(crate) fn source(&self) -> Arc<dyn ReadSource> {
        self.source.clone()
    }
}
