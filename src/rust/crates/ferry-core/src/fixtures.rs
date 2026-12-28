//! The R package's test fixtures, which aren't committed: its tests download
//! them (see `tests/testthat/helper-fixtures.R`).

use std::path::{Path, PathBuf};

/// The fixture at `path`, or None if they haven't been downloaded: the test
/// then passes without having tested anything, unless `FERRY_REQUIRE_FIXTURES`
/// is "true", as on CI. They're in `FERRY_FIXTURES`, if set, as in the R tests.
pub(crate) fn fixture(path: &str) -> Option<PathBuf> {
    let dir = match std::env::var_os("FERRY_FIXTURES") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../tests/testthat/fixtures"),
    };
    let path = dir.join(path);
    if path.exists() {
        return Some(path);
    }
    let required =
        std::env::var("FERRY_REQUIRE_FIXTURES").is_ok_and(|v| v.eq_ignore_ascii_case("true"));
    assert!(!required, "there is no fixture {path:?}");
    eprintln!("skipping: there is no fixture {path:?}");
    None
}
