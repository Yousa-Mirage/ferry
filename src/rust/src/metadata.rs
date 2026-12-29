//! File metadata as R values: the file-level fields, the variables table as a
//! list of columns, and each variable's value labels and SPSS user-defined
//! missing values as R vectors typed like the variable, as haven keeps them in
//! its "labels", "na_values" and "na_range" attributes. The labels of Stata's
//! and SAS's special missing values, which haven puts on tagged NAs, are kept
//! apart, keyed by their codes (`.a`, `.A`, `._`).

use std::path::PathBuf;
use std::sync::Arc;

use ferry_core::{
    Diagnostics, ReadStatFormat, ReadStatMetadata, ScanOptions, VariableMetadata, readstat_metadata,
};
use savvy::{
    NotAvailableValue, OwnedIntegerSexp, OwnedListSexp, OwnedRealSexp, OwnedStringSexp, Sexp,
};

use crate::error::ResultExt;
use crate::interrupts::{InterruptibleFile, Interrupts};
use crate::options;

/// `catalog_file` and `encoding` as the read options of the same names. The
/// problems it works around are recorded in `diagnostics`, and it ends after one
/// of `interrupts`.
pub fn read_metadata(
    path: &str,
    format: ReadStatFormat,
    catalog_file: Option<&str>,
    encoding: Option<&str>,
    diagnostics: Arc<Diagnostics>,
    interrupts: &Arc<Interrupts>,
) -> savvy::Result<ReadStatMetadata> {
    let opts = ScanOptions {
        sas_catalog: catalog_file.map(PathBuf::from),
        stata_encoding: options::encoding(encoding)?,
        diagnostics: Some(diagnostics),
        ..ScanOptions::default()
    };
    let file = InterruptibleFile::new(path, interrupts);
    readstat_metadata(Arc::new(file), format, &opts).r_err()
}

/// The metadata as a named R list: `n_rows`, `label`, `encoding`,
/// `variables` (a list of equal-length columns), and `value_labels`,
/// `missing_labels`, `na_values` and `na_range` (named lists with an element
/// per variable that has them). Unknown values are NA.
pub fn metadata_list(meta: &ReadStatMetadata) -> savvy::Result<Sexp> {
    let vars = &meta.variables[..];
    // R has no 64-bit integer, so a count is a double, exact up to 2^53.
    let n_rows = meta.row_count.map_or_else(r_na, |n| n as f64);

    let (value_labels, missing_labels) = value_labels(vars)?;

    let mut out = OwnedListSexp::new(8, true)?;
    out.set_name_and_value(0, "n_rows", OwnedRealSexp::try_from_scalar(n_rows)?)?;
    out.set_name_and_value(1, "label", optional_string(meta.file_label.as_deref())?)?;
    out.set_name_and_value(2, "encoding", optional_string(meta.encoding.as_deref())?)?;
    out.set_name_and_value(3, "variables", variables(vars)?)?;
    out.set_name_and_value(4, "value_labels", value_labels)?;
    out.set_name_and_value(5, "missing_labels", missing_labels)?;
    out.set_name_and_value(6, "na_values", na_values(vars)?)?;
    out.set_name_and_value(7, "na_range", na_range(vars)?)?;
    Ok(out.into())
}

/// The variables table as a named list of columns.
fn variables(vars: &[VariableMetadata]) -> savvy::Result<Sexp> {
    let strings = |get: fn(&VariableMetadata) -> Option<&str>| {
        string_vector(&vars.iter().map(get).collect::<Vec<_>>())
    };
    let types = vars.iter().map(|v| match v.is_string {
        true => "character",
        false => "numeric",
    });
    let display_widths = vars.iter().map(|v| v.display_width.unwrap_or(i32::na()));

    let mut out = OwnedListSexp::new(7, true)?;
    out.set_name_and_value(0, "name", strings(|v| Some(&v.name))?)?;
    out.set_name_and_value(1, "label", strings(|v| v.label.as_deref())?)?;
    out.set_name_and_value(2, "format", strings(|v| v.format.as_deref())?)?;
    out.set_name_and_value(
        3,
        "type",
        OwnedStringSexp::try_from_slice(types.collect::<Vec<_>>())?,
    )?;
    out.set_name_and_value(
        4,
        "measure",
        lower_case_strings(vars.iter().map(|v| v.measure))?,
    )?;
    out.set_name_and_value(
        5,
        "display_width",
        OwnedIntegerSexp::try_from_slice(display_widths.collect::<Vec<_>>())?,
    )?;
    out.set_name_and_value(
        6,
        "alignment",
        lower_case_strings(vars.iter().map(|v| v.alignment))?,
    )?;
    Ok(out.into())
}

/// Each labelled variable's value labels, as two named lists: its values
/// named by their labels, and the codes of its labelled special missing values
/// (numeric variables only) named by their labels. A variable is in a list only
/// if it has labels of that kind.
fn value_labels(vars: &[VariableMetadata]) -> savvy::Result<(OwnedListSexp, OwnedListSexp)> {
    let mut values = Vec::new();
    let mut missing = Vec::new();
    for var in vars {
        // Strings have no special missing values: `.a` is just text there.
        let (missing_codes, value_codes): (Vec<_>, Vec<_>) = var
            .value_labels
            .iter()
            .map(|(code, label)| (code.as_str(), label.as_str()))
            .partition(|(code, _)| !var.is_string && is_missing_code(code));
        if !value_codes.is_empty() {
            let (codes, labels): (Vec<_>, Vec<_>) = value_codes.into_iter().unzip();
            let codes = Values::of_variable(&codes, var);
            values.push((var.name.as_str(), codes, Some(labels)));
        }
        if !missing_codes.is_empty() {
            let (codes, labels): (Vec<_>, Vec<_>) = missing_codes.into_iter().unzip();
            missing.push((var.name.as_str(), Values::Text(codes), Some(labels)));
        }
    }
    Ok((named_list(values)?, named_list(missing)?))
}

/// Each variable's discrete SPSS user-defined missing values.
fn na_values(vars: &[VariableMetadata]) -> savvy::Result<OwnedListSexp> {
    let mut entries = Vec::new();
    for var in vars.iter().filter(|v| !v.missing_values.is_empty()) {
        let values: Vec<&str> = var.missing_values.iter().map(String::as_str).collect();
        let values = Values::of_variable(&values, var);
        entries.push((var.name.as_str(), values, None));
    }
    named_list(entries)
}

/// Each variable's SPSS user-defined missing range, as `c(low, high)`; open
/// ends are infinite.
fn na_range(vars: &[VariableMetadata]) -> savvy::Result<OwnedListSexp> {
    let mut entries = Vec::new();
    for var in vars {
        if let Some((low, high)) = var.missing_range {
            let range = Values::Numbers(vec![low, high]);
            entries.push((var.name.as_str(), range, None));
        }
    }
    named_list(entries)
}

/// `values` in lower case, as haven reports SPSS measures and alignments; an
/// unknown measure (SPSS's 0) is NA, as in haven.
fn lower_case_strings(
    values: impl Iterator<Item = Option<&'static str>>,
) -> savvy::Result<OwnedStringSexp> {
    let values: Vec<Option<String>> = values
        .map(|value| value.map(str::to_lowercase).filter(|v| v != "unknown"))
        .collect();
    let values: Vec<Option<&str>> = values.iter().map(Option::as_deref).collect();
    string_vector(&values)
}

/// The values of an R vector.
enum Values<'a> {
    Text(Vec<&'a str>),
    Numbers(Vec<f64>),
}

impl<'a> Values<'a> {
    /// `values` (codes as text) typed like `var`, whose they are: text for a
    /// string variable, else numbers (see `numeric_code`).
    fn of_variable(values: &[&'a str], var: &VariableMetadata) -> Self {
        if var.is_string {
            Self::Text(values.to_vec())
        } else {
            Self::Numbers(values.iter().map(|value| numeric_code(value)).collect())
        }
    }
}

// savvy 0.11's `try_from_iter()` reads past the end of an empty iterator, so
// the vectors are built from slices.
fn string_vector(values: &[Option<&str>]) -> savvy::Result<OwnedStringSexp> {
    let values: Vec<&str> = values.iter().map(|v| v.unwrap_or(<&str>::na())).collect();
    OwnedStringSexp::try_from_slice(values)
}

fn optional_string(value: Option<&str>) -> savvy::Result<OwnedStringSexp> {
    OwnedStringSexp::try_from_scalar(value.unwrap_or(<&str>::na()))
}

/// A list of vectors, each with its name, values and the names of those if
/// it has any. The vectors are only created here, one at a time: until one is
/// in the list, nothing protects it from the garbage collector.
fn named_list(entries: Vec<(&str, Values, Option<Vec<&str>>)>) -> savvy::Result<OwnedListSexp> {
    let mut out = OwnedListSexp::new(entries.len(), true)?;
    for (i, (name, values, names)) in entries.into_iter().enumerate() {
        match values {
            Values::Text(values) => {
                let mut vector = OwnedStringSexp::try_from_slice(values)?;
                if let Some(names) = names {
                    vector.set_names(names)?;
                }
                out.set_name_and_value(i, name, vector)?;
            }
            Values::Numbers(values) => {
                let mut vector = OwnedRealSexp::try_from_slice(values)?;
                if let Some(names) = names {
                    vector.set_names(names)?;
                }
                out.set_name_and_value(i, name, vector)?;
            }
        }
    }
    Ok(out)
}

/// The bits of R's `NA_real_`: a NaN whose lower 32 bits are 1954.
const R_NA_BITS: u64 = 0x7FF0_0000_0000_07A2;

fn r_na() -> f64 {
    f64::from_bits(R_NA_BITS)
}

/// Whether `code`, a value-label code of a numeric variable, is a Stata or SAS
/// missing value: `.`, or a special one (`.a` to `.z`, `.A` to `.Z`, `._`).
fn is_missing_code(code: &str) -> bool {
    match code.as_bytes() {
        [b'.'] => true,
        [b'.', tag] => tag.is_ascii_alphabetic() || *tag == b'_',
        _ => false,
    }
}

/// The number a value-label code or SPSS missing value of a numeric variable
/// stands for; NA if it isn't one.
fn numeric_code(code: &str) -> f64 {
    code.parse().unwrap_or_else(|_| r_na())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_parsed() {
        assert_eq!(numeric_code("1").to_bits(), 1.0f64.to_bits());
        assert_eq!(numeric_code("-2.5").to_bits(), (-2.5f64).to_bits());
        assert_eq!(numeric_code(".5").to_bits(), 0.5f64.to_bits());
    }

    #[test]
    fn stata_and_sas_missing_values_are_missing_codes() {
        for code in [".", ".a", ".z", ".A", ".Z", "._"] {
            assert!(is_missing_code(code), "{code}");
        }
    }

    #[test]
    fn numbers_are_not_missing_codes() {
        for code in ["1", "-2.5", ".5", "..", ".ab", ""] {
            assert!(!is_missing_code(code), "{code}");
        }
    }
}
