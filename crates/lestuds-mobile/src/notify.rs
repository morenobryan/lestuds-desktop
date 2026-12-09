//! The change callback, with a guarantee the C ABI needs: once [`Notifier::disarm`]
//! returns, the callback is not running and never runs again, so the caller may free
//! the context it closed over.
//!
//! `fire` is safe to call from inside the callback: the nested call only marks the
//! notifier dirty, and the outer loop calls the callback again after it returns.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError, TryLockError};

/// What the host passes to [`crate::MobileCore::open`].
pub type ChangeCallback = Box<dyn Fn() + Send + Sync>;

pub struct Notifier {
    callback: Mutex<Option<ChangeCallback>>,
    dirty: AtomicBool,
}

impl Notifier {
    pub fn new(callback: ChangeCallback) -> Self {
        Self {
            callback: Mutex::new(Some(callback)),
            dirty: AtomicBool::new(false),
        }
    }

    /// Ask the host to fetch again. Several rapid calls may coalesce into one callback.
    pub fn fire(&self) {
        self.dirty.store(true, Ordering::SeqCst);
        loop {
            let guard = match self.callback.try_lock() {
                Ok(guard) => guard,
                Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                // Another thread (or an outer frame of this one) is in the callback and
                // will see `dirty` before it lets go.
                Err(TryLockError::WouldBlock) => return,
            };
            match guard.as_ref() {
                Some(callback) => {
                    while self.dirty.swap(false, Ordering::SeqCst) {
                        callback();
                    }
                }
                // Disarmed: nobody is listening any more.
                None => self.dirty.store(false, Ordering::SeqCst),
            }
            drop(guard);
            if !self.dirty.load(Ordering::SeqCst) {
                return;
            }
        }
    }

    /// Wait for a callback in flight, then drop the callback for good.
    ///
    /// Must not be called from inside the callback.
    pub fn disarm(&self) {
        self.callback
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.dirty.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    #[test]
    fn fire_calls_the_callback_and_disarm_stops_it() {
        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        let notifier = Notifier::new(Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }));
        notifier.fire();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        notifier.disarm();
        notifier.fire();
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_nested_fire_is_delivered_after_the_callback_returns() {
        let count = Arc::new(AtomicUsize::new(0));
        let notifier: Arc<Mutex<Option<Arc<Notifier>>>> = Arc::new(Mutex::new(None));
        let (seen, inner) = (Arc::clone(&count), Arc::clone(&notifier));
        let built = Arc::new(Notifier::new(Box::new(move || {
            if seen.fetch_add(1, Ordering::SeqCst) == 0 {
                let nested = inner.lock().unwrap().clone().unwrap();
                nested.fire();
            }
        })));
        *notifier.lock().unwrap() = Some(Arc::clone(&built));
        built.fire();
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }
}
