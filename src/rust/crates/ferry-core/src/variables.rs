//! The variables of a file, as its metadata describes them.

use arrow_schema::Field;
use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// A value that a file says something about: that it has a label, or that it is
/// defined as missing.
#[derive(Debug, Clone, PartialEq)]
pub enum Code {
    Number(f64),
    Text(String),
    /// A special missing value, written as Stata and SAS do: `.`, `.a` to `.z`
    /// or `.A` to `.Z`, and `._`.
    Missing(String),
}

impl Code {
    /// The value as text.
    pub fn text(&self) -> Cow<'_, str> {
        match self {
            Self::Number(value) => value.to_string().into(),
            Self::Text(text) | Self::Missing(text) => text.into(),
        }
    }
}

/// What a file records about one of its variables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VariableMetadata {
    pub name: String,
    pub label: Option<String>,
    /// The display format, as the format's own software writes it.
    pub format: Option<String>,
    /// Whether the variable holds text rather than numbers.
    pub is_string: bool,
    /// Pairs of a value and its label, in the file's order. Variables that
    /// share a set of labels in the file share it here.
    pub value_labels: Arc<[(Code, String)]>,
    /// SPSS's level of measurement.
    pub measure: Option<&'static str>,
    pub display_width: Option<i32>,
    pub alignment: Option<&'static str>,
    /// SPSS's user-defined missing values.
    pub missing_values: Vec<Code>,
    /// SPSS's user-defined range of missing values; its open ends are infinite.
    pub missing_range: Option<(f64, f64)>,
}

/// Sets of value labels as users see them, each made once, however many
/// variables have it. `K` tells the sets of a file apart.
pub(crate) struct SharedLabels<K>(HashMap<K, Arc<[(Code, String)]>>);

impl<K: Hash + Eq> SharedLabels<K> {
    pub(crate) fn new() -> Self {
        Self(HashMap::new())
    }

    /// The set of `key`, which is `labels` unless there is one already.
    pub(crate) fn get<'a, C>(
        &mut self,
        key: K,
        labels: impl IntoIterator<Item = &'a (C, String)>,
        code: impl Fn(&'a C) -> Code,
    ) -> Arc<[(Code, String)]>
    where
        C: 'a,
    {
        let labels = labels.into_iter();
        let new = || labels.map(|(key, label)| (code(key), label.clone()));
        Arc::clone(self.0.entry(key).or_insert_with(|| new().collect()))
    }
}

/// The key of a variable's label in the metadata of its column's [`Field`].
const LABEL_KEY: &str = "ferry.label";

/// The label of the variable that `field` is the column of, if it has one.
pub fn label_of_field(field: &Field) -> Option<&str> {
    field.metadata().get(LABEL_KEY).map(String::as_str)
}

/// `field`, as that of the column of a variable with this `label`.
pub(crate) fn label_field(mut field: Field, label: Option<&str>) -> Field {
    if let Some(label) = label {
        let metadata = field.metadata_mut();
        metadata.insert(LABEL_KEY.to_string(), label.to_string());
    }
    field
}
