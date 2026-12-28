//! Value labels for SAS columns from a format catalog (`.sas7bcat`).
//!
//! A SAS file only names each column's display format; the labels live in a
//! separate catalog. A column is labelled when the catalog has a format with
//! its format's name (compared as the catalog reader normalises names:
//! uppercase, without trailing dots), as in ReadStat and haven.

use crate::sas::catalog::{CatalogKey, CatalogMap};
use crate::sas::types::Column;

/// A catalog key as text: the number, the string, or SAS's missing-value
/// notation (`.`, `.A` to `.Z`, `._`).
fn catalog_key_text(key: &CatalogKey) -> String {
    match key {
        CatalogKey::Numeric(v) => v.to_string(),
        CatalogKey::Text(s) => s.clone(),
        CatalogKey::Missing(None) => ".".to_string(),
        CatalogKey::Missing(Some(tag)) => format!(".{tag}"),
    }
}

/// The catalog format a column with display format `format` uses, if any.
pub(crate) fn catalog_format<'a>(
    catalog: &'a CatalogMap,
    format: &str,
) -> Option<&'a [(CatalogKey, String)]> {
    let name = format.trim_end_matches('.').to_uppercase();
    if name.is_empty() {
        return None;
    }
    catalog.get(&name).map(Vec::as_slice)
}

/// The value labels `catalog` gives `column`: its values as text, and their
/// labels.
pub(crate) fn catalog_labels(catalog: &CatalogMap, column: &Column) -> Vec<(String, String)> {
    catalog_format(catalog, &column.format)
        .unwrap_or_default()
        .iter()
        .map(|(key, label)| (catalog_key_text(key), label.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_keys_use_sas_notation() {
        assert_eq!(catalog_key_text(&CatalogKey::Missing(None)), ".");
        assert_eq!(catalog_key_text(&CatalogKey::Missing(Some('A'))), ".A");
        assert_eq!(catalog_key_text(&CatalogKey::Numeric(2.0)), "2");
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
