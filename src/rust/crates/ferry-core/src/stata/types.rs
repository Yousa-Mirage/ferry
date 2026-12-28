use crate::variables::VariableMetadata;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    Little,
    Big,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumericType {
    Byte,
    Int,
    Long,
    Float,
    Double,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VarType {
    Numeric(NumericType),
    Str(u16),
    StrL,
}

#[derive(Debug, Clone)]
pub struct Header {
    pub version: u16,
    pub endian: Endian,
    pub nvars: u32,
    pub nobs: u64,
    pub data_label: Option<String>,
    pub timestamp: Option<String>,
}

/// What the data reader needs to know about a variable. What users see is what
/// [`crate::stata::reader::StataReader::variables`] returns.
#[derive(Debug, Clone)]
pub struct Variable {
    pub name: String,
    pub var_type: VarType,
    pub format: Option<String>,
    pub value_label_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Metadata {
    pub variables: Vec<Variable>,
    /// The variables without their value labels.
    pub table: Vec<VariableMetadata>,
    /// The sets of value labels, by name.
    pub value_labels: HashMap<String, ValueLabels>,
    pub sort_order: Vec<u32>,
    pub byte_order: Endian,
    pub row_count: u64,
    pub data_label: Option<String>,
    pub timestamp: Option<String>,
    pub storage_widths: Vec<u16>,
    pub data_offset: Option<u64>,
    pub strls_offset: Option<u64>,
    pub value_labels_offset: Option<u64>,
    pub encoding: &'static encoding_rs::Encoding,
    /// Where the data readers record the problems they work around; set by
    /// [`crate::stata::reader::StataReader::set_diagnostics`].
    pub diagnostics: Option<std::sync::Arc<crate::Diagnostics>>,
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            variables: Vec::new(),
            table: Vec::new(),
            value_labels: HashMap::new(),
            sort_order: Vec::new(),
            byte_order: Endian::Little,
            row_count: 0,
            data_label: None,
            timestamp: None,
            storage_widths: Vec::new(),
            data_offset: None,
            strls_offset: None,
            value_labels_offset: None,
            encoding: encoding_rs::WINDOWS_1252,
            diagnostics: None,
        }
    }
}

/// The values and labels of a set of value labels, in file order.
pub type ValueLabels = Vec<(i32, String)>;
