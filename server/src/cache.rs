//! Keeps answers for a few seconds, so many open pages make one call to the node.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use tokio::sync::Mutex as AsyncMutex;

use crate::pve::{Level, Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    History(Range),
    Tasks,
    /// `None` on nodes whose log has no levels.
    Log(Option<Level>),
}

type Key = (i64, What);
type Slot = Arc<AsyncMutex<Option<(Instant, Bytes)>>>;

#[derive(Clone, Default)]
pub struct Cache {
    slots: Arc<Mutex<HashMap<Key, Slot>>>,
}

impl Cache {
    /// Gives the kept answer, or waits for `read`. Requests for the same key wait for one another.
    pub async fn get<E>(
        &self,
        key: Key,
        keep: Duration,
        read: impl Future<Output = Result<Bytes, E>>,
    ) -> Result<Bytes, E> {
        let slot = {
            let mut slots = self.lock();
            let now = Instant::now();
            // A slot that someone holds is in use. The others go when they expire.
            slots.retain(|_, slot| {
                Arc::strong_count(slot) > 1
                    || slot
                        .try_lock()
                        .is_ok_and(|kept| kept.as_ref().is_some_and(|(expires, _)| *expires > now))
            });
            slots.entry(key).or_default().clone()
        };
        let mut kept = slot.lock().await;
        if let Some((expires, bytes)) = &*kept
            && *expires > Instant::now()
        {
            return Ok(bytes.clone());
        }
        *kept = None;
        let bytes = read.await?;
        *kept = Some((Instant::now() + keep, bytes.clone()));
        Ok(bytes)
    }

    pub fn forget(&self, node: i64) {
        self.lock().retain(|(id, _), _| *id != node);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(cache: &Cache, node: i64, keep: u64, text: &'static str) -> Bytes {
        let answer = async { Ok::<_, ()>(Bytes::from_static(text.as_bytes())) };
        let keep = Duration::from_millis(keep);
        cache.get((node, What::Tasks), keep, answer).await.unwrap()
    }

    #[tokio::test]
    async fn answers_expire() {
        let cache = Cache::default();
        assert_eq!(read(&cache, 1, 30, "a").await, "a");
        assert_eq!(read(&cache, 1, 30, "b").await, "a");
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(read(&cache, 2, 30, "c").await, "c");
        assert_eq!(cache.lock().len(), 1);
        assert_eq!(read(&cache, 1, 30, "b").await, "b");
    }

    #[tokio::test]
    async fn a_changed_node_is_forgotten() {
        let cache = Cache::default();
        read(&cache, 1, 10_000, "a").await;
        read(&cache, 2, 10_000, "a").await;
        cache.forget(1);
        assert_eq!(read(&cache, 1, 10_000, "b").await, "b");
        assert_eq!(read(&cache, 2, 10_000, "b").await, "a");
    }
}
