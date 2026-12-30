use crate::error::ErrorKind;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Invalid magic number in file header")]
    InvalidMagicNumber,

    #[error("can't read the SAS format catalog: {0}")]
    Catalog(#[source] Box<Error>),

    #[error("Decompression failed: {0}")]
    Decompression(String),

    #[error("Invalid RLE command: 0x{0:02X}")]
    InvalidRleCommand(u8),

    #[error("Buffer access out of bounds: offset={offset}, length={length}")]
    BufferOutOfBounds { offset: usize, length: usize },

    #[error("no description of the data found")]
    MissingMetadata,

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("UTF-8 conversion error: {0}")]
    Utf8(#[from] std::str::Utf8Error),

    #[error("Encoding error: {0}")]
    Encoding(String),

    #[error("Parse error: {0}")]
    Parse(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub(crate) fn kind(&self) -> ErrorKind {
        match self {
            Self::Io(e) => e.into(),
            Self::InvalidMagicNumber => ErrorKind::WrongFormat,
            Self::Catalog(e) => e.kind(),
            Self::Decompression(_)
            | Self::InvalidRleCommand(_)
            | Self::BufferOutOfBounds { .. }
            | Self::MissingMetadata
            | Self::Utf8(_)
            | Self::Encoding(_)
            | Self::Parse(_) => ErrorKind::Damaged,
        }
    }
}
