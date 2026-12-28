//! Panics, which are bugs, as R errors.
//!
//! savvy turns a panic into an R error too, but its panic hook prints with R,
//! on whatever thread the panic is: R may only be called from the main one.

use std::panic::{AssertUnwindSafe, catch_unwind, set_hook};
use std::sync::{Mutex, PoisonError};

/// The first panic since `as_errors()` was called, with where it was.
static FIRST: Mutex<Option<String>> = Mutex::new(None);

fn first() -> Option<String> {
    FIRST.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Run `read`, the body of a `#[savvy]` function, all of whose threads are done
/// when it returns. If it fails after a panic, on any of them, the error says
/// where that was.
pub fn as_errors<T>(read: impl FnOnce() -> savvy::Result<T>) -> savvy::Result<T> {
    first();
    // Instead of savvy's, which has kept the one before to put it back.
    set_hook(Box::new(|panic| {
        let mut first = FIRST.lock().unwrap_or_else(PoisonError::into_inner);
        first.get_or_insert_with(|| panic.to_string().replace('\0', "\\0"));
    }));
    let result = catch_unwind(AssertUnwindSafe(read))
        .unwrap_or_else(|_| Err(savvy::Error::new("it panicked")));
    match (result, first()) {
        (Err(_), Some(panic)) => Err(savvy::Error::new(format!("a bug in ferry: {panic}"))),
        (result, _) => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The only test here, as there is one panic hook for all threads.
    #[test]
    fn panics_become_errors_without_the_hook_of_savvy() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let savvys_hook = || {
            set_hook(Box::new(|_| {
                CALLS.fetch_add(1, Ordering::SeqCst);
            }));
        };

        savvys_hook();
        let error = as_errors::<()>(|| panic!("on this thread")).unwrap_err();
        assert!(error.to_string().starts_with("a bug in ferry: panicked at"));
        assert!(error.to_string().ends_with("on this thread"));

        savvys_hook();
        let error = as_errors::<()>(|| {
            let other = std::thread::spawn(|| panic!("on another thread"));
            other.join().map_err(|_| savvy::Error::new("it failed"))
        })
        .unwrap_err();
        assert!(error.to_string().ends_with("on another thread"));

        savvys_hook();
        let error = as_errors::<()>(|| Err(savvy::Error::new("not a panic"))).unwrap_err();
        assert_eq!(error.to_string(), "not a panic");

        assert_eq!(CALLS.load(Ordering::SeqCst), 0);
        let _ = std::panic::take_hook();
    }
}
