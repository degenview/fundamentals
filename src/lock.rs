use std::sync::{Mutex, MutexGuard, PoisonError};

/// Locks, recovering from a panic elsewhere: every guarded value here stays whole between
/// statements.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
