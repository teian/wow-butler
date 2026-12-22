use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures::future::join_all;
use wow_butler_services::async_limiter::AsyncLimiter;

#[tokio::test]
async fn async_limiter_bounds_parallel_work_and_releases_slots() {
    let limit = Arc::new(AtomicUsize::new(2));
    let limiter = AsyncLimiter::new({
        let limit = limit.clone();
        move || limit.load(Ordering::SeqCst)
    });
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let tasks = (0..8).map(|_| {
        let limiter = limiter.clone();
        let active = active.clone();
        let peak = peak.clone();
        async move {
            let _permit = limiter.acquire().await;
            let current = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(current, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(15)).await;
            active.fetch_sub(1, Ordering::SeqCst);
        }
    });
    join_all(tasks).await;

    assert!(peak.load(Ordering::SeqCst) <= 2);
    assert_eq!(limiter.running(), 0);
    let result = limiter.run(async { Err::<(), _>("synthetic") }).await;
    assert!(result.is_err());
    assert_eq!(limiter.running(), 0);
    assert_eq!(limiter.run(async { 42 }).await, 42);
}

#[tokio::test]
async fn async_limiter_rereads_limit_and_waits_for_a_free_slot() {
    let limit = Arc::new(AtomicUsize::new(1));
    let limiter = AsyncLimiter::new({
        let limit = limit.clone();
        move || limit.load(Ordering::SeqCst)
    });
    let first = limiter.acquire().await;
    assert!(
        tokio::time::timeout(Duration::from_millis(25), limiter.acquire())
            .await
            .is_err()
    );

    // Growing the setting wakes a waiter without requiring the first permit
    // to be dropped; shrinking below one still behaves as one.
    limit.store(2, Ordering::SeqCst);
    let second = tokio::time::timeout(Duration::from_secs(1), limiter.acquire())
        .await
        .unwrap();
    assert_eq!(limiter.running(), 2);
    drop(first);
    drop(second);
    assert_eq!(limiter.running(), 0);

    limit.store(0, Ordering::SeqCst);
    let only = limiter.acquire().await;
    assert!(
        tokio::time::timeout(Duration::from_millis(25), limiter.acquire())
            .await
            .is_err()
    );
    drop(only);
}
