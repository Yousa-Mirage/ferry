//! File metadata as R values: the file-level fields, the variables table as a
//! list of columns, and each variable's value labels and SPSS user-defined
//! missing values as R vectors typed like the variable, as haven keeps them in
//! its "labels", "na_values" and "na_range" attributes. The labels of Stata's
//! and SAS's special missing values, which haven puts on tagged NAs, are kept
//! apart, keyed by their codes (`.a`, `.A`, `._`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use ferry_core::{
    Code, Diagnostics, ReadStatFormat, ReadStatMetadata, ScanOptions, VariableMetadata,
    readstat_metadata,
};
use savvy::{
    NotAvailableValue, OwnedIntegerSexp, OwnedListSexp, OwnedRealSexp, OwnedStringSexp, Sexp,
};

use crate::error::Failure;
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
) -> Result<ReadStatMetadata, Failure> {
    let opts = ScanOptions {
        sas_catalog: options::catalog(catalog_file, interrupts),
        stata_encoding: options::encoding(encoding)?,
        diagnostics: Some(diagnostics),
        ..ScanOptions::default()
    };
    let file = InterruptibleFile::new(path, interrupts);
    Ok(readstat_metadata(Arc::new(file), format, &opts)?)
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
/// if it has labels of that kind. Variables that share a set of labels share
/// the vectors, as a file can have a large set for hundreds of variables.
fn value_labels(vars: &[VariableMetadata]) -> savvy::Result<(OwnedListSexp, OwnedListSexp)> {
    let mut values = Vec::new();
    let mut missing = Vec::new();
    // Where the vectors of a set are in the two lists.
    let mut sets: HashMap<_, (Option<usize>, Option<usize>)> = HashMap::new();
    for var in vars.iter().filter(|var| !var.value_labels.is_empty()) {
        let name = var.name.as_str();
        // A set's vectors also depend on the type of the variable.
        let set = (var.value_labels.as_ptr(), var.is_string);
        if let Some(&(in_values, in_missing)) = sets.get(&set) {
            values.extend(in_values.map(|i| (name, Values::Entry(i), None)));
            missing.extend(in_missing.map(|i| (name, Values::Entry(i), None)));
            continue;
        }
        let labels = var.value_labels.iter();
        let (missing_codes, value_codes): (Vec<_>, Vec<_>) = labels
            .map(|(code, label)| (code, label.as_str()))
            .partition(|(code, _)| !var.is_string && matches!(code, Code::Missing(_)));
        let in_values = (!value_codes.is_empty()).then_some(values.len());
        let in_missing = (!missing_codes.is_empty()).then_some(missing.len());
        sets.insert(set, (in_values, in_missing));
        if !value_codes.is_empty() {
            let (codes, labels): (Vec<_>, Vec<_>) = value_codes.into_iter().unzip();
            let codes = Values::of_variable(codes, var);
            values.push((name, codes, Some(labels)));
        }
        if !missing_codes.is_empty() {
            let (codes, labels): (Vec<_>, Vec<_>) = missing_codes.into_iter().unzip();
            missing.push((name, Values::text(codes), Some(labels)));
        }
    }
    Ok((named_list(values)?, named_list(missing)?))
}

/// Each variable's discrete SPSS user-defined missing values.
fn na_values(vars: &[VariableMetadata]) -> savvy::Result<OwnedListSexp> {
    let mut entries = Vec::new();
    for var in vars.iter().filter(|v| !v.missing_values.is_empty()) {
        let values = Values::of_variable(&var.missing_values, var);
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
    Text(Vec<Cow<'a, str>>),
    Numbers(Vec<f64>),
    /// The vector, with its names, of an earlier entry of the same list.
    Entry(usize),
}

impl<'a> Values<'a> {
    /// `codes` typed like `var`, whose they are: text for a string variable,
    /// else numbers. Text that a damaged file gives a number is NA.
    fn of_variable(codes: impl IntoIterator<Item = &'a Code>, var: &VariableMetadata) -> Self {
        if var.is_string {
            return Self::text(codes);
        }
        let numbers = codes.into_iter().map(|code| match code {
            Code::Number(value) => *value,
            Code::Text(_) | Code::Missing(_) => r_na(),
        });
        Self::Numbers(numbers.collect())
    }

    fn text(codes: impl IntoIterator<Item = &'a Code>) -> Self {
        Self::Text(codes.into_iter().map(Code::text).collect())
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
            Values::Entry(earlier) => {
                if let Some(vector) = out.get_by_index(earlier) {
                    out.set_name_and_value(i, name, vector)?;
                }
            }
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
