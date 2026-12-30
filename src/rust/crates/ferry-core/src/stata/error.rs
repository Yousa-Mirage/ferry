use crate::error::ErrorKind;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("not a Stata file")]
    NotStata,

    #[error("unsupported version: {0}")]
    UnsupportedVersion(u16),

    #[error("Invalid type code: {0}")]
    InvalidTypeCode(u16),

    #[error("Missing required metadata")]
    MissingMetadata,

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("UTF-8 conversion error: {0}")]
    Utf8(#[from] std::str::Utf8Error),

    #[error("Parse error: {0}")]
    Parse(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn kind(&self) -> ErrorKind {
        match self {
            Self::Io(e) => e.into(),
            Self::NotStata => ErrorKind::WrongFormat,
            Self::UnsupportedVersion(version) => ErrorKind::UnsupportedVersion(*version),
            Self::InvalidTypeCode(_) | Self::MissingMetadata | Self::Utf8(_) | Self::Parse(_) => {
                ErrorKind::Damaged
            }
        }
    }
}
