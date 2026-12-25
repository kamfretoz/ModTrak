use std::sync::{Mutex, MutexGuard, TryLockError};

/// A [`Mutex`] wrapper that recovers transparently from poisoning.
#[derive(Debug, Default)]
pub struct UnpoisonedMutex<T>(Mutex<T>);

impl<T> UnpoisonedMutex<T> {
    /// Creates a new unlocked mutex wrapping `value`.
    #[inline]
    pub const fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }

    /// Acquires the mutex, recovering the inner value if a previous holder panicked.
    #[inline]
    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Attempts to acquire the mutex without blocking, recovering from poisoning.
    #[inline]
    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        match self.0.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(err)) => Some(err.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}
