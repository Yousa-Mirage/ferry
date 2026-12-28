//! File metadata as R values: the file-level fields, the variables table as a
//! list of columns, and each variable's value labels and SPSS user-defined
//! missing values as R vectors typed like the variable, as haven keeps them in
//! its "labels", "na_values" and "na_range" attributes. The labels of Stata's
//! and SAS's special missing values, which haven puts on tagged NAs, are kept
//! apart, keyed by their codes (`.a`, `.A`, `._`).

use std::sync::Arc;

use polars_readstat_rs::{
    ReadStatFormat, ReadStatMetadata, ScanOptions, VariableMetadata, readstat_metadata,
};
use savvy::{
    NotAvailableValue, OwnedIntegerSexp, OwnedListSexp, OwnedRealSexp, OwnedStringSexp, Sexp,
};

use crate::error::ResultExt;
use crate::options;

/// `catalog_file` and `encoding` as the read options of the same names.
pub fn read_metadata(
    path: &str,
    format: ReadStatFormat,
    catalog_file: Option<&str>,
    encoding: Option<&str>,
) -> savvy::Result<ReadStatMetadata> {
    let opts = ScanOptions {
        sas_catalog: options::read_catalog(catalog_file, None)?.map(Arc::new),
        stata_encoding: options::encoding(encoding)?,
        ..ScanOptions::default()
    };
    readstat_metadata(path, format, &opts).r_err()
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
fn value_labels(vars: &[VariableMetadata]) -> savvy::Result<(Sexp, Sexp)> {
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
            values.push((
                var.name.as_str(),
                typed_values(&codes, var.is_string, Some(&labels))?,
            ));
        }
        if !missing_codes.is_empty() {
            let (codes, labels): (Vec<_>, Vec<_>) = missing_codes.into_iter().unzip();
            let mut out = OwnedStringSexp::try_from_slice(codes)?;
            out.set_names(&labels)?;
            missing.push((var.name.as_str(), out.into()));
        }
    }
    Ok((named_list(values)?, named_list(missing)?))
}

/// Each variable's discrete SPSS user-defined missing values.
fn na_values(vars: &[VariableMetadata]) -> savvy::Result<Sexp> {
    let mut entries = Vec::new();
    for var in vars.iter().filter(|v| !v.missing_values.is_empty()) {
        let values: Vec<&str> = var.missing_values.iter().map(String::as_str).collect();
        entries.push((
            var.name.as_str(),
            typed_values(&values, var.is_string, None)?,
        ));
    }
    named_list(entries)
}

/// Each variable's SPSS user-defined missing range, as `c(low, high)`; open
/// ends are infinite.
fn na_range(vars: &[VariableMetadata]) -> savvy::Result<Sexp> {
    let mut entries = Vec::new();
    for var in vars {
        if let Some((low, high)) = var.missing_range {
            let range = OwnedRealSexp::try_from_slice([low, high])?;
            entries.push((var.name.as_str(), range.into()));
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

/// `values` (codes as text) as an R vector typed like their variable:
/// character for a string variable, else double (see `numeric_code`); named
/// by `labels` if given.
fn typed_values(values: &[&str], is_string: bool, labels: Option<&[&str]>) -> savvy::Result<Sexp> {
    if is_string {
        let mut out = OwnedStringSexp::try_from_slice(values)?;
        if let Some(labels) = labels {
            out.set_names(labels)?;
        }
        Ok(out.into())
    } else {
        let numbers = values.iter().map(|value| numeric_code(value));
        let mut out = OwnedRealSexp::try_from_slice(numbers.collect::<Vec<_>>())?;
        if let Some(labels) = labels {
            out.set_names(labels)?;
        }
        Ok(out.into())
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

fn named_list(entries: Vec<(&str, Sexp)>) -> savvy::Result<Sexp> {
    let mut out = OwnedListSexp::new(entries.len(), true)?;
    for (i, (name, value)) in entries.into_iter().enumerate() {
        out.set_name_and_value(i, name, value)?;
    }
    Ok(out.into())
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
