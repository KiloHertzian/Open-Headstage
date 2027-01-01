//! One-item hand-over between threads that never waits.

use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

/// Holds at most one boxed item. Every call is a single atomic exchange, so it
/// is safe on the audio thread as long as the boxes it gets are not dropped
/// there.
pub struct Mailbox<T>(AtomicPtr<T>);

impl<T> Mailbox<T> {
    pub fn new() -> Self {
        Self(AtomicPtr::new(ptr::null_mut()))
    }

    /// Stores an item and gives back the one it replaces.
    pub fn put(&self, item: Box<T>) -> Option<Box<T>> {
        let old = self.0.swap(Box::into_raw(item), Ordering::AcqRel);
        // SAFETY: a non-null pointer came from `Box::into_raw`, and the exchange
        // made this caller its only owner.
        (!old.is_null()).then(|| unsafe { Box::from_raw(old) })
    }

    pub fn take(&self) -> Option<Box<T>> {
        if self.is_empty() {
            return None;
        }
        let old = self.0.swap(ptr::null_mut(), Ordering::AcqRel);
        // SAFETY: as in `put`.
        (!old.is_null()).then(|| unsafe { Box::from_raw(old) })
    }

    pub fn is_empty(&self) -> bool {
        self.0.load(Ordering::Acquire).is_null()
    }
}

impl<T> Drop for Mailbox<T> {
    fn drop(&mut self) {
        drop(self.take());
    }
}

// SAFETY: the mailbox moves whole boxes between threads and never shares a
// reference to their content.
unsafe impl<T: Send> Send for Mailbox<T> {}
unsafe impl<T: Send> Sync for Mailbox<T> {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn newest_item_wins_and_the_old_one_comes_back() {
        let slot = Mailbox::new();
        assert!(slot.take().is_none());
        assert!(slot.put(Box::new(1)).is_none());
        assert_eq!(slot.put(Box::new(2)).as_deref(), Some(&1));
        assert_eq!(slot.take().as_deref(), Some(&2));
        assert!(slot.is_empty());
    }

    #[test]
    fn every_item_arrives_once_or_is_returned() {
        let slot = Arc::new(Mailbox::new());
        let reader = {
            let slot = slot.clone();
            std::thread::spawn(move || {
                let mut sum = 0u64;
                loop {
                    match slot.take() {
                        Some(v) if *v == u64::MAX => return sum,
                        Some(v) => sum += *v,
                        None => std::hint::spin_loop(),
                    }
                }
            })
        };
        let mut returned = 0u64;
        for i in 1..=100_000u64 {
            returned += slot.put(Box::new(i)).map_or(0, |v| *v);
        }
        while !slot.is_empty() {
            std::hint::spin_loop();
        }
        slot.put(Box::new(u64::MAX));
        assert_eq!(reader.join().unwrap() + returned, 100_000 * 100_001 / 2);
    }
}
