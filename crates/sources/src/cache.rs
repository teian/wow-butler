use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::addon_source::SourceResult;

type Listings = Arc<Vec<Map<String, Value>>>;
type CacheState = Option<(Instant, Listings)>;

/// Insertion-ordered provider listings cached for a fixed TTL. Clones share
/// the same cache, and concurrent misses are serialized so only one fetch runs.
#[derive(Clone, Debug)]
pub(crate) struct TimedCache {
    ttl: Duration,
    state: Arc<tokio::sync::Mutex<CacheState>>,
}

impl TimedCache {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            state: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }

    pub(crate) async fn get_or_fetch(
        &self,
        fetch: impl Future<Output = SourceResult<Vec<Map<String, Value>>>>,
    ) -> SourceResult<Listings> {
        let mut state = self.state.lock().await;
        if let Some((loaded_at, items)) = state.as_ref() {
            if loaded_at.elapsed() < self.ttl {
                return Ok(Arc::clone(items));
            }
        }
        let items = Arc::new(fetch.await?);
        *state = Some((Instant::now(), Arc::clone(&items)));
        Ok(items)
    }
}
