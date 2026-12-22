//! Async dynamic concurrency limiter for network downloads.
//!
//! Unlike the core's blocking limiter, this permit can be held across `.await`
//! without blocking a runtime worker. The limit is re-read on every acquire.

use std::future::Future;
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

struct Inner {
    limit: Box<dyn Fn() -> usize + Send + Sync + 'static>,
    running: Mutex<usize>,
    notify: Notify,
}

/// Cloneable limiter; clones share the same running count and waiters.
#[derive(Clone)]
pub struct AsyncLimiter {
    inner: Arc<Inner>,
}

/// A held download slot, released on drop on every return/error path.
pub struct AsyncPermit {
    inner: Arc<Inner>,
}

impl AsyncLimiter {
    pub fn new(limit: impl Fn() -> usize + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(Inner {
                limit: Box::new(limit),
                running: Mutex::new(0),
                notify: Notify::new(),
            }),
        }
    }

    pub fn running(&self) -> usize {
        *self.inner.running.lock().unwrap()
    }

    pub async fn acquire(&self) -> AsyncPermit {
        loop {
            // Register before checking so a release between the check and the
            // await cannot leave this waiter asleep indefinitely.
            let notified = self.inner.notify.notified();
            let limit = (self.inner.limit)().max(1);
            {
                let mut running = self.inner.running.lock().unwrap();
                if *running < limit {
                    *running += 1;
                    return AsyncPermit {
                        inner: self.inner.clone(),
                    };
                }
            }
            notified.await;
        }
    }

    pub async fn run<F: Future>(&self, task: F) -> F::Output {
        let _permit = self.acquire().await;
        task.await
    }
}

impl Drop for AsyncPermit {
    fn drop(&mut self) {
        {
            let mut running = self.inner.running.lock().unwrap();
            *running = running.saturating_sub(1);
        }
        self.inner.notify.notify_waiters();
    }
}
