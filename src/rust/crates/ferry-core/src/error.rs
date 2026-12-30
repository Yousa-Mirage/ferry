//! Why a file couldn't be read.
//!
//! The text of an error is for debugging: it names what the parser met. Callers
//! word it for their users by its [`ErrorKind`].

use std::io;

use arrow_schema::ArrowError;

/// Why a file couldn't be read.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Sas(#[from] crate::sas::Error),
    #[error(transparent)]
    Stata(#[from] crate::stata::Error),
    #[error(transparent)]
    Spss(#[from] crate::spss::Error),
    #[error("fewer rows than the {0} its header records")]
    MissingRows(u64),
    #[error("the file has no column named {0:?}")]
    UnknownColumn(String),
    #[error("the file has more than one column named {0:?}")]
    RepeatedColumn(String),
    #[error("column {0:?} can't have special or user-defined missing values")]
    NoMissingCodes(String),
    #[error(
        "the file has a column named {codes_name:?}, as the missing codes of {column:?} would be"
    )]
    MissingCodesName { column: String, codes_name: String },
    /// Something that no file should cause.
    #[error("{0}")]
    Bug(String),
}

impl From<ArrowError> for ReadError {
    fn from(e: ArrowError) -> Self {
        Self::Bug(e.to_string())
    }
}

pub type ReadResult<T> = std::result::Result<T, ReadError>;

/// What went wrong in a read, as far as its user can do something about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    /// The file ends too early: before the rows its header records, if that is
    /// how many there should be.
    Truncated { recorded_rows: Option<u64> },
    /// The file isn't of the format it was read as.
    WrongFormat,
    /// The file is of a version of its format that can't be read.
    UnsupportedVersion(u16),
    /// The file has something that its format doesn't allow, or that isn't
    /// known.
    Damaged,
    /// The read asks for a column of this name, which the file doesn't have.
    UnknownColumn(String),
    /// The read asks for a column of this name, which the file has more than
    /// one of.
    RepeatedColumn(String),
    /// The read asks for the missing codes of this column, which can't have any.
    NoMissingCodes(String),
    /// The read adds a column named `codes_name` with the missing codes of
    /// `column`, but the file has one of that name.
    MissingCodesName { column: String, codes_name: String },
    /// The operating system couldn't read the file, with what it says.
    System(String),
    /// A bug.
    Bug,
}

impl ErrorKind {
    pub(crate) const TRUNCATED: Self = Self::Truncated {
        recorded_rows: None,
    };

    /// The kind's name, for callers that report it, e.g. as a condition class.
    pub fn id(&self) -> &'static str {
        match self {
            Self::Truncated { .. } => "truncated",
            Self::WrongFormat => "wrong_format",
            Self::UnsupportedVersion(_) => "unsupported_version",
            Self::Damaged => "damaged",
            Self::UnknownColumn(_) => "unknown_column",
            Self::RepeatedColumn(_) => "repeated_column",
            Self::NoMissingCodes(_) => "no_missing_codes",
            Self::MissingCodesName { .. } => "missing_codes_name",
            Self::System(_) => "system",
            Self::Bug => "bug",
        }
    }

    /// The kind's fields as `(name, value)` text, for callers that report
    /// them. A field that is `None` is left out.
    pub fn details(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::Truncated { recorded_rows } => recorded_rows
                .iter()
                .map(|rows| ("recorded_rows", rows.to_string()))
                .collect(),
            Self::UnsupportedVersion(version) => vec![("version", version.to_string())],
            Self::UnknownColumn(column)
            | Self::RepeatedColumn(column)
            | Self::NoMissingCodes(column) => vec![("column", column.clone())],
            Self::MissingCodesName { column, codes_name } => vec![
                ("column", column.clone()),
                ("codes_name", codes_name.clone()),
            ],
            Self::System(reason) => vec![("reason", reason.clone())],
            Self::WrongFormat | Self::Damaged | Self::Bug => Vec::new(),
        }
    }
}

impl From<&io::Error> for ErrorKind {
    fn from(error: &io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::UnexpectedEof => Self::TRUNCATED,
            // Compressed data that isn't, or a place no file can have.
            io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput => Self::Damaged,
            _ => Self::System(error.to_string()),
        }
    }
}

impl ReadError {
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Io(e) => e.into(),
            Self::Sas(e) => e.kind(),
            Self::Stata(e) => e.kind(),
            Self::Spss(e) => e.kind(),
            Self::MissingRows(recorded) => ErrorKind::Truncated {
                recorded_rows: Some(*recorded),
            },
            Self::UnknownColumn(column) => ErrorKind::UnknownColumn(column.clone()),
            Self::RepeatedColumn(column) => ErrorKind::RepeatedColumn(column.clone()),
            Self::NoMissingCodes(column) => ErrorKind::NoMissingCodes(column.clone()),
            Self::MissingCodesName { column, codes_name } => ErrorKind::MissingCodesName {
                column: column.clone(),
                codes_name: codes_name.clone(),
            },
            Self::Bug(_) => ErrorKind::Bug,
        }
    }

    /// Whether it is about the SAS format catalog, not the file itself.
    pub fn in_catalog(&self) -> bool {
        matches!(self, Self::Sas(crate::sas::Error::Catalog(_)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_of_the_system_are_told_from_those_of_the_file() {
        let kind = |kind: io::ErrorKind| ReadError::from(io::Error::from(kind)).kind();
        assert_eq!(kind(io::ErrorKind::UnexpectedEof), ErrorKind::TRUNCATED);
        assert_eq!(kind(io::ErrorKind::InvalidInput), ErrorKind::Damaged);
        assert_eq!(kind(io::ErrorKind::PermissionDenied).id(), "system");
    }

    #[test]
    fn an_error_in_a_catalog_is_of_the_kind_it_would_be_in_a_file() {
        let error = |e| ReadError::from(crate::sas::Error::Catalog(Box::new(e)));
        let not_a_catalog = error(crate::sas::Error::InvalidMagicNumber);
        assert_eq!(not_a_catalog.kind(), ErrorKind::WrongFormat);
        assert!(not_a_catalog.in_catalog());
    }
}
