pub(crate) mod data;
pub(crate) mod dates;
pub(crate) mod encoding;
pub(crate) mod error;
pub(crate) mod header;
pub(crate) mod metadata;
pub(crate) mod types;
pub(crate) mod value;

pub mod reader;

pub use error::{Error, Result};
pub use reader::StataReader;
pub use types::{Endian, Header, Metadata, NumericType, VarType};
