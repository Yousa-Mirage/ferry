use crate::error::ErrorKind;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("not an SPSS file")]
    NotSpss,
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("fewer rows than the {0} its header records")]
    MissingRows(u64),
    #[error("Parse error: {0}")]
    Parse(String),
    /// Something that no file should cause.
    #[error("{0}")]
    Bug(String),
}

impl Error {
    /// The error of a file that was cut off.
    pub fn unexpected_end() -> Self {
        Self::Io(std::io::ErrorKind::UnexpectedEof.into())
    }

    pub(crate) fn kind(&self) -> ErrorKind {
        match self {
            Self::Io(e) => e.into(),
            Self::NotSpss => ErrorKind::WrongFormat,
            Self::MissingRows(recorded) => ErrorKind::Truncated {
                recorded_rows: Some(*recorded),
            },
            Self::Parse(_) => ErrorKind::Damaged,
            Self::Bug(_) => ErrorKind::Bug,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;
