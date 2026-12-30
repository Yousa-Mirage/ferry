use crate::encoding::TextEncoding;
use crate::source::ReadSource;
use crate::stata::error::Result;
use crate::stata::header::read_header;
use crate::stata::metadata::{read_metadata, value_label_code};
use crate::stata::types::{Header, Metadata};
use crate::stata::value::missing_rules;
use crate::variables::{SharedLabels, VariableMetadata};
use std::io::BufReader;
use std::sync::Arc;

/// Main reader for Stata .dta files
pub struct StataReader {
    source: Arc<dyn ReadSource>,
    header: Header,
    metadata: Metadata,
}

impl StataReader {
    /// Decodes the file's text with `encoding` instead of the format's default
    /// (UTF-8 from format 118, else Windows-1252) if given.
    pub fn open(source: Arc<dyn ReadSource>, encoding: Option<TextEncoding>) -> Result<Self> {
        // A file may have thousands of sets of value labels, each read in parts.
        let mut file = BufReader::with_capacity(1 << 16, source.open_reader()?);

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
    /// form here, as a read of the data doesn't need them so.
    pub(crate) fn variables(&self) -> Vec<VariableMetadata> {
        let rules = missing_rules(self.header.version);
        let mut table = self.metadata.table.clone();
        let mut sets = SharedLabels::new();
        for (variable, stored) in table.iter_mut().zip(&self.metadata.variables) {
            if let Some(name) = &stored.value_label_name
                && let Some(labels) = self.metadata.value_labels.get(name)
            {
                let code = |value: &i32| value_label_code(*value, rules);
                variable.value_labels = sets.get(name, labels, code);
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
