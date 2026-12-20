use std::sync::{Mutex, MutexGuard, PoisonError};

/// Locks a mutex, recovering the inner guard if a previous holder panicked. Poisoning is ignored
/// because every guarded state in Redline is validated before use.
pub trait MutexExt<T> {
    fn lock_ok(&self) -> MutexGuard<'_, T>;
}

impl<T> MutexExt<T> for Mutex<T> {
    fn lock_ok(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
