//! The variables of a file, as its metadata describes them.

/// What a file records about one of its variables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VariableMetadata {
    pub name: String,
    pub label: Option<String>,
    /// The display format, as the format's own software writes it.
    pub format: Option<String>,
    /// Whether the variable holds text rather than numbers.
    pub is_string: bool,
    /// Pairs of a value, as text, and its label, in the file's order.
    pub value_labels: Vec<(String, String)>,
    /// SPSS's level of measurement.
    pub measure: Option<&'static str>,
    pub display_width: Option<i32>,
    pub alignment: Option<&'static str>,
    /// SPSS's user-defined missing values, as text.
    pub missing_values: Vec<String>,
    /// SPSS's user-defined range of missing values; its open ends are infinite.
    pub missing_range: Option<(f64, f64)>,
}
