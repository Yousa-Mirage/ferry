use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{}", crate::source::reason(.0))]
    Io(#[from] std::io::Error),
    #[error("Parse error: {0}")]
    Parse(String),
    #[error("Unsupported: {0}")]
    Unsupported(String),
}

impl Error {
    /// The error of a file that was cut off.
    pub fn unexpected_end() -> Self {
        Self::Io(std::io::ErrorKind::UnexpectedEof.into())
    }
}

pub type Result<T> = std::result::Result<T, Error>;
