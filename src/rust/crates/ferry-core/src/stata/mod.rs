pub mod data;
mod dates;
mod encoding;
mod error;
mod header;
mod io;
mod metadata;
mod reader;
mod types;
mod value;

pub use error::Error;
pub use reader::StataReader;
