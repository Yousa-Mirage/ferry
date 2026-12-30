//! Value labels for SAS columns from a format catalog (`.sas7bcat`).
//!
//! A SAS file only names each column's display format; the labels live in a
//! separate catalog. A column is labelled when the catalog has a format with
//! its format's name (compared as the catalog reader normalises names:
//! uppercase, without trailing dots), as in ReadStat and haven.

use crate::sas::catalog::{CatalogKey, CatalogMap};
use crate::sas::types::Column;
use crate::variables::{Code, SharedLabels, VariableMetadata};

/// The value a catalog key stands for.
fn code(key: &CatalogKey) -> Code {
    match key {
        CatalogKey::Numeric(value) => Code::Number(*value),
        CatalogKey::Text(text) => Code::Text(text.clone()),
        CatalogKey::Missing(None) => Code::Missing(".".to_string()),
        CatalogKey::Missing(Some(tag)) => Code::Missing(format!(".{tag}")),
    }
}

/// The name and the labels of the catalog format a column with display format
/// `format` uses, if any.
pub(crate) fn catalog_format<'a>(
    catalog: &'a CatalogMap,
    format: &str,
) -> Option<(&'a str, &'a [(CatalogKey, String)])> {
    let name = format.trim_end_matches('.').to_uppercase();
    if name.is_empty() {
        return None;
    }
    let (name, labels) = catalog.get_key_value(&name)?;
    Some((name, labels))
}

/// Give `variables`, those of `columns`, the value labels `catalog` has for
/// their formats.
pub(crate) fn add_catalog_labels(
    variables: &mut [VariableMetadata],
    columns: &[Column],
    catalog: &CatalogMap,
) {
    let mut sets = SharedLabels::new();
    for (variable, column) in variables.iter_mut().zip(columns) {
        if let Some((name, labels)) = catalog_format(catalog, &column.format) {
            variable.value_labels = sets.get(name, labels, code);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_keys_use_sas_notation() {
        let missing = |text: &str| Code::Missing(text.to_string());
        assert_eq!(code(&CatalogKey::Missing(None)), missing("."));
        assert_eq!(code(&CatalogKey::Missing(Some('A'))), missing(".A"));
        assert_eq!(code(&CatalogKey::Missing(Some('_'))), missing("._"));
    }

    #[test]
    fn formats_match_by_normalised_name() {
        let mut catalog = CatalogMap::new();
        catalog.insert("$GENDER".to_string(), vec![]);
        assert!(catalog_format(&catalog, "$gender.").is_some());
        assert!(catalog_format(&catalog, "GENDER").is_none());
        assert!(catalog_format(&catalog, "").is_none());
    }
}
