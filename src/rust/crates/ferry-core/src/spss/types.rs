use crate::encoding::TextEncoding;
use crate::spss::error::{Error, Result};
use crate::times::TimeKind;
use crate::variables::{Code, VariableMetadata};

/// The system-missing value.
pub const SAV_MISSING_DOUBLE: u64 = 0xFFEFFFFFFFFFFFFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    Little,
    Big,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarType {
    Numeric,
    Str,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ValueLabelKey {
    Double(f64),
    Str(String),
}

impl From<&ValueLabelKey> for Code {
    fn from(key: &ValueLabelKey) -> Self {
        match key {
            ValueLabelKey::Double(value) => Self::Number(*value),
            ValueLabelKey::Str(value) => Self::Text(value.clone()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Header {
    pub endian: Endian,
    pub compression: i32,
    pub row_count: i32,
    pub bias: f64,
    /// The file's label, padded and in the encoding its dictionary records.
    pub file_label: Vec<u8>,
}

/// What the data reader needs to know about a variable. What users see of it
/// (label, format, measure, ...) is in `Metadata.table`.
#[derive(Debug, Clone)]
pub struct ColumnPlan {
    pub name: String,
    pub short_name: String,
    pub var_type: VarType,
    pub width: usize,      // number of 8-byte segments
    pub string_len: usize, // declared string length in bytes (0 for numeric)
    pub time_kind: Option<TimeKind>,
    /// The position of its value labels in `Metadata.value_labels`.
    pub value_labels: Option<usize>,
    pub offset: usize, // segment offset within row
    /// The lowest and highest number of its range of user-defined missing
    /// values, as they are stored.
    pub missing_range: Option<(f64, f64)>,
    /// Its other user-defined missing values.
    pub missing_doubles: Vec<f64>,
    pub missing_strings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Metadata {
    pub variables: Vec<ColumnPlan>,
    /// What the file says about each of `variables`, except for its value
    /// labels: see [`Metadata::described_variables`].
    pub table: Vec<VariableMetadata>,
    pub file_label: String,
    pub row_count: u64,
    pub data_offset: Option<u64>,
    pub encoding: TextEncoding,
    /// The warning if `encoding` isn't the one the file says.
    pub unsupported_encoding: Option<crate::WarningKind>,
    /// The sets of value labels, each of which can be that of many variables.
    pub value_labels: Vec<ValueLabels>,
    /// Where the data readers record the problems they work around; set by
    /// [`crate::spss::reader::SpssReader::set_diagnostics`].
    pub diagnostics: Option<std::sync::Arc<crate::Diagnostics>>,
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            variables: Vec::new(),
            table: Vec::new(),
            file_label: String::new(),
            row_count: 0,
            data_offset: None,
            encoding: TextEncoding::WINDOWS_1252,
            unsupported_encoding: None,
            value_labels: Vec::new(),
            diagnostics: None,
        }
    }
}

impl Metadata {
    /// Bytes of a row, uncompressed.
    pub fn row_len(&self) -> usize {
        self.variables.iter().map(|v| v.width * 8).sum()
    }

    /// Where the rows start in the file.
    pub fn data_start(&self) -> Result<u64> {
        self.data_offset
            .ok_or_else(|| Error::Parse("missing data offset".to_string()))
    }

    /// What the file says about each variable, with a copy of its value labels.
    pub fn described_variables(&self) -> Vec<VariableMetadata> {
        let mut variables = self.table.clone();
        for (variable, plan) in variables.iter_mut().zip(&self.variables) {
            let labels = plan.value_labels.map(|i| &self.value_labels[i]);
            variable.value_labels = labels
                .into_iter()
                .flatten()
                .map(|(key, label)| (key.into(), label.clone()))
                .collect();
        }
        variables
    }
}

/// Values and their labels, in the file's order.
pub type ValueLabels = Vec<(ValueLabelKey, String)>;
