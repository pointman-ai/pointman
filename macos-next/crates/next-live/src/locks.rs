//! Locks that outlive a panic (VEL-87). A thread that panics while it holds a std Mutex poisons it, and every
//! `lock().unwrap()` after panics too: one panic on a background thread (a loader, the events, a terminal's hub) would
//! take the window down the next time it read the board. What next-live keeps behind its locks is caches, handles and
//! queues, each changed by whole assignments, inserts and pushes, with nothing that must hold across two of them; so
//! what a panicking thread left is still sound (at worst a cache a load short, which the next load fills). This
//! [`Mutex`] takes it back (`PoisonError::into_inner`) and never fails: its `lock()` gives `Result<_, Infallible>`, so
//! the crate's `.lock().unwrap()` reads as it did and can't panic. The panic itself is in the panic log (the app's
//! crashlog.rs).

use std::convert::Infallible;
use std::sync::{MutexGuard, PoisonError};

/// `std::sync::Mutex`, its poison ignored.
#[derive(Default)]
pub struct Mutex<T: ?Sized>(std::sync::Mutex<T>);

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Mutex<T> {
        Mutex(std::sync::Mutex::new(value))
    }

    pub fn into_inner(self) -> Result<T, Infallible> {
        Ok(self.0.into_inner().unwrap_or_else(PoisonError::into_inner))
    }
}

impl<T: ?Sized> Mutex<T> {
    /// The lock, poisoned or not.
    pub fn lock(&self) -> Result<MutexGuard<'_, T>, Infallible> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// A thread panicked while it held it (tests).
    #[cfg(test)]
    pub fn is_poisoned(&self) -> bool {
        self.0.is_poisoned()
    }
}

impl<T: ?Sized + std::fmt::Debug> std::fmt::Debug for Mutex<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_a_panic_poisoned_still_locks_with_what_was_in_it() {
        let m = std::sync::Arc::new(Mutex::new(vec![1]));
        let held = m.clone();
        let _ = std::thread::spawn(move || {
            let mut v = held.lock().unwrap();
            v.push(2);
            panic!("a background panic, the lock held");
        })
        .join();
        assert!(m.is_poisoned());
        m.lock().unwrap().push(3);
        assert_eq!(*m.lock().unwrap(), [1, 2, 3]);
        let m = std::sync::Arc::try_unwrap(m).unwrap();
        assert_eq!(m.into_inner().unwrap(), [1, 2, 3]);
    }
}
