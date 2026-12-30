//! Panics, which are bugs, as failures of a read.
//!
//! savvy turns a panic into an R error, but its panic hook prints with R,
//! on whatever thread the panic is: R may only be called from the main one.

use std::panic::{AssertUnwindSafe, catch_unwind, set_hook};
use std::sync::{Mutex, PoisonError};

use crate::error::Failure;

/// The first panic since `as_failures()` was called, with where it was.
static FIRST: Mutex<Option<String>> = Mutex::new(None);

fn first() -> Option<String> {
    FIRST.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Run `read`, the body of a `#[savvy]` function, all of whose threads are done
/// when it returns. If it fails after a panic, on any of them, the error says
/// where that was.
pub fn as_failures<T>(read: impl FnOnce() -> Result<T, Failure>) -> Result<T, Failure> {
    first();
    // Instead of savvy's, which has kept the one before to put it back.
    set_hook(Box::new(|panic| {
        let mut first = FIRST.lock().unwrap_or_else(PoisonError::into_inner);
        first.get_or_insert_with(|| panic.to_string());
    }));
    let result = catch_unwind(AssertUnwindSafe(read))
        .unwrap_or_else(|_| Err(Failure::Bug("it panicked".to_string())));
    match (result, first()) {
        (Err(_), Some(panic)) => Err(Failure::Bug(panic)),
        (result, _) => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The only test here, as there is one panic hook for all threads.
    #[test]
    fn panics_become_failures_without_the_hook_of_savvy() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let savvys_hook = || {
            set_hook(Box::new(|_| {
                CALLS.fetch_add(1, Ordering::SeqCst);
            }));
        };
        let bug = |result: Result<(), Failure>| match result {
            Err(Failure::Bug(text)) => text,
            other => panic!("{other:?}"),
        };

        savvys_hook();
        let text = bug(as_failures(|| panic!("on this thread")));
        assert!(text.starts_with("panicked at"));
        assert!(text.ends_with("on this thread"));

        savvys_hook();
        let text = bug(as_failures(|| {
            let other = std::thread::spawn(|| panic!("on another thread"));
            other.join().map_err(|_| Failure::TextTooLong)
        }));
        assert!(text.ends_with("on another thread"));

        savvys_hook();
        let result = as_failures::<()>(|| Err(Failure::TextTooLong));
        assert!(matches!(result, Err(Failure::TextTooLong)));

        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
        let _ = std::panic::take_hook();
    }
}
