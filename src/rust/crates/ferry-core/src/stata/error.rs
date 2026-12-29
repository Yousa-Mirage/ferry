use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Unsupported format/version: {0}")]
    UnsupportedFormat(String),

    #[error("Invalid type code: {0}")]
    InvalidTypeCode(u16),

    #[error("Missing required metadata")]
    MissingMetadata,

    #[error("{}", crate::source::reason(.0))]
    Io(#[from] std::io::Error),

    #[error("UTF-8 conversion error: {0}")]
    Utf8(#[from] std::str::Utf8Error),

    #[error("Parse error: {0}")]
    Parse(String),
}

pub type Result<T> = std::result::Result<T, Error>;
