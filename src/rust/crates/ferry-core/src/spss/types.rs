use crate::variables::VariableMetadata;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatClass {
    Date,
    DateTime,
    Time,
    Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ValueLabelKey {
    Double(f64),
    Str(String),
}

#[derive(Debug, Clone)]
pub struct Header {
    pub version: u32,
    pub endian: Endian,
    pub compression: i32,
    pub nominal_case_size: i32,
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
    pub format_class: Option<FormatClass>,
    pub value_label: Option<String>,
    pub offset: usize, // segment offset within row
    pub missing_range: bool,
    pub missing_doubles: Vec<f64>,
    pub missing_strings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Metadata {
    pub variables: Vec<ColumnPlan>,
    /// What the file says about each of `variables`.
    pub table: Vec<VariableMetadata>,
    pub file_label: String,
    pub row_count: u64,
    pub data_offset: Option<u64>,
    pub encoding: &'static encoding_rs::Encoding,
    pub value_labels: Vec<ValueLabel>,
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
            encoding: encoding_rs::WINDOWS_1252,
            value_labels: Vec::new(),
            diagnostics: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ValueLabel {
    pub name: String,
    pub mapping: Vec<(ValueLabelKey, String)>,
}
