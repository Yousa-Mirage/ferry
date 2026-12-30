//! Why a read failed, as an R value for `abort_read()` in `R/errors.R`, which
//! words it: no text from here is an R error.

use std::io;

use ferry_core::{ErrorKind, ReadError};
use savvy::{OwnedListSexp, OwnedLogicalSexp, OwnedStringSexp, Sexp};

/// Why a read failed.
#[derive(Debug)]
pub enum Failure {
    Read(ReadError),
    /// The file has more rows than an R data frame can have.
    TooManyRows(usize),
    /// The file has a text that is too long for R.
    TextTooLong,
    /// Something that no file should cause.
    Bug(String),
    /// An error or interrupt of R itself, which goes on with it.
    R(savvy::Error),
}

impl From<ReadError> for Failure {
    fn from(e: ReadError) -> Self {
        Self::Read(e)
    }
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        Self::Read(e.into())
    }
}

impl From<savvy::Error> for Failure {
    fn from(e: savvy::Error) -> Self {
        match e {
            savvy::Error::Aborted(_) => Self::R(e),
            // Of values passed between R and Rust.
            _ => Self::Bug(e.to_string()),
        }
    }
}

impl Failure {
    fn id(&self) -> &'static str {
        match self {
            Self::Read(e) => e.kind().id(),
            Self::TooManyRows(_) => "too_many_rows",
            Self::TextTooLong => "text_too_long",
            Self::Bug(_) | Self::R(_) => ErrorKind::Bug.id(),
        }
    }

    fn details(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::Read(e) => e.kind().details(),
            Self::TooManyRows(rows) => vec![("rows", rows.to_string())],
            Self::TextTooLong | Self::Bug(_) | Self::R(_) => Vec::new(),
        }
    }

    /// What happened, for debugging.
    fn text(&self) -> String {
        match self {
            Self::Read(e) => e.to_string(),
            Self::TooManyRows(rows) => format!("{rows} rows"),
            Self::TextTooLong => "a text too long for R".to_string(),
            Self::Bug(text) => text.clone(),
            Self::R(e) => e.to_string(),
        }
    }
}

/// `result`, or if the read failed a list with one element, `failure`: a list
/// of `id` (its kind, e.g. `"truncated"`), `details` (a named character vector
/// of the kind's fields), `in_catalog` (whether it is about the SAS catalog,
/// not the file) and `text`.
pub fn or_failure(result: Result<Sexp, Failure>) -> savvy::Result<Sexp> {
    let failure = match result {
        Ok(value) => return Ok(value),
        Err(Failure::R(e)) => return Err(e),
        Err(failure) => failure,
    };
    let in_catalog = matches!(&failure, Failure::Read(e) if e.in_catalog());

    let mut list = OwnedListSexp::new(4, true)?;
    list.set_name_and_value(0, "id", OwnedStringSexp::try_from_scalar(failure.id())?)?;
    list.set_name_and_value(1, "details", named_text(&failure.details())?)?;
    list.set_name_and_value(
        2,
        "in_catalog",
        OwnedLogicalSexp::try_from_scalar(in_catalog)?,
    )?;
    list.set_name_and_value(
        3,
        "text",
        OwnedStringSexp::try_from_scalar(without_nuls(&failure.text()))?,
    )?;
    let mut out = OwnedListSexp::new(1, true)?;
    out.set_name_and_value(0, "failure", list)?;
    out.into()
}

/// `fields`, names and their values, as a named character vector.
pub fn named_text(fields: &[(&'static str, String)]) -> savvy::Result<OwnedStringSexp> {
    let mut out = OwnedStringSexp::new(fields.len())?;
    for (i, (_, value)) in fields.iter().enumerate() {
        out.set_elt(i, &without_nuls(value))?;
    }
    out.set_names(fields.iter().map(|(name, _)| *name).collect::<Vec<_>>())?;
    Ok(out)
}

/// R's strings can't hold a NUL, which text of a damaged file may.
fn without_nuls(text: &str) -> String {
    text.replace('\0', "\\0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nuls_in_a_text_are_escaped() {
        assert_eq!(without_nuls("invalid digit '\0'"), "invalid digit '\\0'");
    }

    #[test]
    fn an_error_of_savvy_is_a_bug() {
        let failure = Failure::from(savvy::Error::new("not a string"));
        assert_eq!(failure.id(), "bug");
        assert_eq!(failure.text(), "not a string");
    }
}
