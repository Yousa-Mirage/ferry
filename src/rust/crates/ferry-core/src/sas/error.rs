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

    #[error("Invalid RDC command: 0x{0:02X}")]
    InvalidRdcCommand(u8),

    #[error("Buffer access out of bounds: offset={offset}, length={length}")]
    BufferOutOfBounds { offset: usize, length: usize },

    #[error("no description of the data found; the file may be truncated or damaged")]
    MissingMetadata,

    #[error("{}", crate::source::reason(.0))]
    Io(#[from] std::io::Error),

    #[error("UTF-8 conversion error: {0}")]
    Utf8(#[from] std::str::Utf8Error),

    #[error("Encoding error: {0}")]
    Encoding(String),

    #[error("Parse error: {0}")]
    Parse(String),
}

pub type Result<T> = std::result::Result<T, Error>;
