//! Dynamic concurrency limiter — ported from `lib/core/util/limiter.dart`.
//!
//! Runs at most `limit` operations at the same time; further operations wait.
//! The limit is re-read whenever a slot is acquired, so a changed setting
//! applies to the next operations, and values below one are treated as one.
//!
//! The Dart original is `Future`-based; this is the synchronous equivalent
//! (the core crate is intentionally free of an async runtime) built on a
//! `Mutex` + `Condvar` counting semaphore. A slot is always released when the
//! guard drops, including when the operation panics.

use std::sync::{Condvar, Mutex};

/// A dynamic limiter bounding how many operations hold a slot concurrently.
pub struct Limiter {
    limit: Box<dyn Fn() -> usize + Send + Sync>,
    running: Mutex<usize>,
    condvar: Condvar,
}

/// A held slot. Releases the slot when dropped (including during unwind).
pub struct Permit<'a> {
    limiter: &'a Limiter,
}

impl Limiter {
    /// `limit` is re-read on every acquire so limit changes apply to the next
    /// operations.
    pub fn new(limit: impl Fn() -> usize + Send + Sync + 'static) -> Self {
        Self {
            limit: Box::new(limit),
            running: Mutex::new(0),
            condvar: Condvar::new(),
        }
    }

    fn max_concurrent(&self) -> usize {
        (self.limit)().max(1)
    }

    /// Number of slots currently held.
    pub fn running(&self) -> usize {
        *self.running.lock().unwrap()
    }

    /// Try to acquire a slot without blocking. Returns `None` when at the limit.
    pub fn try_acquire(&self) -> Option<Permit<'_>> {
        let mut running = self.running.lock().unwrap();
        if *running >= self.max_concurrent() {
            return None;
        }
        *running += 1;
        Some(Permit { limiter: self })
    }

    /// Acquire a slot, blocking until one is free.
    pub fn acquire(&self) -> Permit<'_> {
        let mut running = self.running.lock().unwrap();
        while *running >= self.max_concurrent() {
            running = self.condvar.wait(running).unwrap();
        }
        *running += 1;
        Permit { limiter: self }
    }

    /// Run `task` while holding a slot; the slot is released afterwards, even
    /// if the task panics.
    pub fn run<T>(&self, task: impl FnOnce() -> T) -> T {
        let _permit = self.acquire();
        task()
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut running = self.limiter.running.lock().unwrap();
        *running = running.saturating_sub(1);
        // Wake waiters; each re-checks the (possibly changed) limit.
        self.limiter.condvar.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn limit_bound() {
        let limiter = Limiter::new(|| 2);
        let p1 = limiter.try_acquire().unwrap();
        let p2 = limiter.try_acquire().unwrap();
        assert_eq!(limiter.running(), 2);
        assert!(limiter.try_acquire().is_none(), "at the limit");
        drop(p1);
        assert_eq!(limiter.running(), 1);
        assert!(limiter.try_acquire().is_some(), "slot freed");
        drop(p2);
    }

    #[test]
    fn limit_below_one_treated_as_one() {
        let limiter = Limiter::new(|| 0);
        let p1 = limiter.try_acquire().unwrap();
        assert!(limiter.try_acquire().is_none(), "limit 0 behaves as 1");
        drop(p1);
    }

    #[test]
    fn failing_task_frees_slot() {
        let limiter = Limiter::new(|| 1);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            limiter.run(|| -> () { panic!("boom") });
        }));
        assert!(result.is_err());
        assert_eq!(limiter.running(), 0, "slot freed after panic");
        assert!(limiter.try_acquire().is_some());
    }

    #[test]
    fn dynamic_limit_change() {
        let limit = Arc::new(AtomicUsize::new(1));
        let l2 = limit.clone();
        let limiter = Limiter::new(move || l2.load(Ordering::SeqCst));
        let p1 = limiter.try_acquire().unwrap();
        assert!(limiter.try_acquire().is_none(), "limit 1");
        // Grow the limit; the next acquire re-reads it. Keep permits bound so
        // the running count accumulates.
        limit.store(3, Ordering::SeqCst);
        let p2 = limiter.try_acquire().unwrap();
        let p3 = limiter.try_acquire().unwrap();
        assert!(limiter.try_acquire().is_none(), "now at 3");
        drop(p1);
        drop(p2);
        drop(p3);
    }

    #[test]
    fn blocks_until_slot_free() {
        let limiter = Arc::new(Limiter::new(|| 1));
        let held = limiter.acquire();
        let l2 = limiter.clone();
        let acquired = Arc::new(AtomicUsize::new(0));
        let a2 = acquired.clone();
        let handle = std::thread::spawn(move || {
            let _p = l2.acquire();
            a2.store(1, Ordering::SeqCst);
        });
        // Give the thread a moment; it should still be blocked.
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert_eq!(acquired.load(Ordering::SeqCst), 0, "still blocked at limit");
        drop(held);
        handle.join().unwrap();
        assert_eq!(acquired.load(Ordering::SeqCst), 1, "acquired after release");
    }
}
