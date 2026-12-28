//! Turning Rust errors into R errors.

use std::fmt::Display;

pub trait ResultExt<T> {
    /// Convert the error into an R error carrying its message.
    fn r_err(self) -> savvy::Result<T>;
}

impl<T, E: Display> ResultExt<T> for Result<T, E> {
    fn r_err(self) -> savvy::Result<T> {
        // R's strings can't hold a NUL, which text of a damaged file may.
        self.map_err(|e| savvy::Error::new(e.to_string().replace('\0', "\\0")))
    }
}

#[cfg(test)]
mod tests {
    use super::ResultExt;

    #[test]
    fn nuls_in_a_message_are_escaped() {
        let error = Err::<(), _>("invalid digit '\0'").r_err().unwrap_err();
        assert_eq!(error.to_string(), "invalid digit '\\0'");
    }
}
