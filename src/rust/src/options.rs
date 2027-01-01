//! Read options passed from R.

use std::sync::Arc;

use ferry_core::{
    Diagnostics, MissingCodeOptions, ReadSource, ReadStatFormat, ScanOptions, TextEncoding,
};
use savvy::{ListSexp, NumericScalar, Sexp, StringSexp};

use crate::interrupts::{InterruptibleFile, Interrupts};

/// The suffix of the column that holds a column's missing codes.
const MISSING_CODES_SUFFIX: &str = "_missing";

pub fn parse_format(format: &str) -> savvy::Result<ReadStatFormat> {
    match format {
        "sas" => Ok(ReadStatFormat::Sas),
        "xpt" => Ok(ReadStatFormat::SasXpt),
        "stata" => Ok(ReadStatFormat::Stata),
        "spss" => Ok(ReadStatFormat::Spss),
        "por" => Ok(ReadStatFormat::Por),
        other => Err(savvy::Error::new(format!("unknown format: {other:?}"))),
    }
}

/// How to read a file: the named list `read_impl()` builds. The R side has
/// checked every value; NULL means "not set".
pub struct ReadOptions {
    pub columns: Option<Vec<String>>,
    pub skip: usize,
    pub n_max: Option<usize>,
    pub threads: Option<usize>,
    pub value_labels: bool,
    pub empty_as_na: bool,
    /// Keep SPSS user-defined missing values instead of reading them as null.
    pub user_na: bool,
    /// Read dates, datetimes and times as such, not as the stored numbers.
    pub convert_dates: bool,
    /// A SAS format catalog (`.sas7bcat`) with the value labels.
    pub catalog_file: Option<String>,
    /// The text encoding of a Stata file, as an encoding label.
    pub encoding: Option<String>,
    /// The columns to report the missing codes of, in a column after each.
    pub missing_codes: Option<MissingCodes>,
}

/// Which columns `missing_codes` asks for.
pub enum MissingCodes {
    /// Every column that can have special or user-defined missing values.
    All,
    /// These columns.
    Columns(Vec<String>),
}

const NAMES: [&str; 11] = [
    "columns",
    "skip",
    "n_max",
    "threads",
    "value_labels",
    "empty_as_na",
    "user_na",
    "convert_dates",
    "catalog_file",
    "encoding",
    "missing_codes",
];

impl TryFrom<ListSexp> for ReadOptions {
    type Error = savvy::Error;

    fn try_from(list: ListSexp) -> savvy::Result<Self> {
        // Keep the two sides in sync: every option is passed, and only those.
        if let Some(name) = list.names_iter().find(|name| !NAMES.contains(name)) {
            return Err(savvy::Error::new(format!("unknown read option `{name}`")));
        }
        let options = Self {
            columns: get(&list, "columns")?
                .map(|x| StringSexp::try_from(x).map(|s| s.iter().map(String::from).collect()))
                .transpose()?,
            skip: count(&list, "skip")?.unwrap_or(0),
            n_max: count(&list, "n_max")?,
            threads: count(&list, "threads")?,
            value_labels: flag(&list, "value_labels")?,
            empty_as_na: flag(&list, "empty_as_na")?,
            user_na: flag(&list, "user_na")?,
            convert_dates: flag(&list, "convert_dates")?,
            catalog_file: string(&list, "catalog_file")?,
            encoding: string(&list, "encoding")?,
            missing_codes: missing_codes(&list)?,
        };
        Ok(options)
    }
}

impl ReadOptions {
    /// The crate's options for this read, which records its warnings in
    /// `diagnostics` and ends after one of `interrupts`.
    pub fn scan_options(
        &self,
        diagnostics: Arc<Diagnostics>,
        interrupts: &Arc<Interrupts>,
    ) -> savvy::Result<ScanOptions> {
        Ok(ScanOptions {
            columns: self.columns.clone(),
            offset: self.skip,
            n_rows: self.n_max,
            threads: self.threads,
            value_labels_as_strings: self.value_labels,
            missing_string_as_null: self.empty_as_na,
            keep_user_missing: self.user_na,
            convert_dates: self.convert_dates,
            sas_catalog: catalog(self.catalog_file.as_deref(), interrupts),
            stata_encoding: encoding(self.encoding.as_deref())?,
            missing_codes: self.missing_codes.as_ref().map(|codes| MissingCodeOptions {
                columns: match codes {
                    MissingCodes::All => None,
                    MissingCodes::Columns(names) => Some(names.clone()),
                },
                suffix: MISSING_CODES_SUFFIX.to_string(),
            }),
            diagnostics: Some(diagnostics),
            ..ScanOptions::default()
        })
    }
}

/// The SAS format catalog at `path`, if one is given.
pub fn catalog(path: Option<&str>, interrupts: &Arc<Interrupts>) -> Option<Arc<dyn ReadSource>> {
    path.map(|path| Arc::new(InterruptibleFile::new(path, interrupts)) as _)
}

/// The encoding an encoding label (e.g. `"latin1"`, `"GBK"`) names, if it's
/// one text can be read in: an ASCII-compatible one.
pub fn encoding_for_label(label: &str) -> Option<TextEncoding> {
    TextEncoding::for_label(label).filter(|e| e.is_ascii_compatible())
}

/// The encoding `label` names, if one is given. The R side has checked it.
pub fn encoding(label: Option<&str>) -> savvy::Result<Option<TextEncoding>> {
    label
        .map(|label| {
            encoding_for_label(label)
                .ok_or_else(|| savvy::Error::new(format!("unknown encoding {label:?}")))
        })
        .transpose()
}

/// Option `name`, or `None` if it's NULL.
fn get(list: &ListSexp, name: &str) -> savvy::Result<Option<Sexp>> {
    let value = list
        .get(name)
        .ok_or_else(|| savvy::Error::new(format!("read option `{name}` is missing")))?;
    Ok((!value.is_null()).then_some(value))
}

fn string(list: &ListSexp, name: &str) -> savvy::Result<Option<String>> {
    get(list, name)?
        .map(|x| <&str>::try_from(x).map(String::from))
        .transpose()
}

fn count(list: &ListSexp, name: &str) -> savvy::Result<Option<usize>> {
    get(list, name)?
        .map(|x| NumericScalar::try_from(x)?.as_usize())
        .transpose()
}

/// `missing_codes`: NULL (none), TRUE (all) or a character vector of columns.
fn missing_codes(list: &ListSexp) -> savvy::Result<Option<MissingCodes>> {
    let Some(value) = get(list, "missing_codes")? else {
        return Ok(None);
    };
    if value.is_string() {
        let names = StringSexp::try_from(value)?
            .iter()
            .map(String::from)
            .collect();
        return Ok(Some(MissingCodes::Columns(names)));
    }
    Ok(bool::try_from(value)?.then_some(MissingCodes::All))
}

fn flag(list: &ListSexp, name: &str) -> savvy::Result<bool> {
    let value = get(list, name)?
        .ok_or_else(|| savvy::Error::new(format!("read option `{name}` can't be NULL")))?;
    bool::try_from(value)
}

#[cfg(test)]
mod tests {
    use super::encoding_for_label;

    #[test]
    fn encodings_have_the_names_of_the_web_and_of_code_pages() {
        let name = |label| encoding_for_label(label).map(|e| e.name());
        assert_eq!(name("cp850"), Some("CP850"));
        assert_eq!(name("latin1"), Some("ISO-8859-1"));
        assert_eq!(name("cp1252"), Some("windows-1252"));
        assert_eq!(name("GBK"), Some("GBK"));
        assert_eq!(name(" utf8 "), Some("UTF-8"));
        assert_eq!(name("klingon"), None);
        assert_eq!(name("x-user-defined"), None);
    }

    #[test]
    fn only_ascii_compatible_encodings_are_accepted() {
        assert!(encoding_for_label("utf-16le").is_none());
        assert!(encoding_for_label("iso-2022-kr").is_none());
    }
}
