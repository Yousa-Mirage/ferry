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

pub type Result<T> = std::result::Result<T, Error>;
