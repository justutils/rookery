//! Keeps answers for a few seconds, so many open pages make one call to the node.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use tokio::sync::Mutex as AsyncMutex;

use crate::pve::{GuestId, Level, Range};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    History(Range),
    Tasks,
    /// The values of a guest, or of the node, for a period of Proxmox VE.
    Busy(Option<GuestId>, &'static str),
    /// `None` on nodes whose log has no levels.
    Log(Option<Level>),
}

type Key = (i64, What);
type Slot<E> = Arc<AsyncMutex<Option<Kept<E>>>>;

struct Kept<E> {
    expires: Instant,
    answer: Result<Bytes, E>,
}

#[derive(Clone)]
pub struct Cache<E> {
    slots: Arc<Mutex<HashMap<Key, Slot<E>>>>,
}

impl<E> Default for Cache<E> {
    fn default() -> Self {
        Cache {
            slots: Arc::default(),
        }
    }
}

impl<E: Clone> Cache<E> {
    /// Gives the kept answer, or waits for `read`. Requests for the same key wait for one
    /// another. A failure goes to those that were waiting for it, and to nobody after.
    pub async fn get(
        &self,
        key: Key,
        keep: Duration,
        read: impl Future<Output = Result<Bytes, E>>,
    ) -> Result<Bytes, E> {
        let asked = Instant::now();
        let slot = {
            let mut slots = self.lock();
            // A slot that someone holds is in use. The others go when they expire.
            slots.retain(|_, slot| {
                Arc::strong_count(slot) > 1
                    || slot
                        .try_lock()
                        .is_ok_and(|kept| kept.as_ref().is_some_and(|kept| kept.expires > asked))
            });
            slots.entry(key).or_default().clone()
        };
        let mut kept = slot.lock().await;
        // Who waited longer than an answer is kept still gets that answer.
        if let Some(Kept { expires, answer }) = &*kept
            && *expires > asked
        {
            return answer.clone();
        }
        *kept = None;
        let answer = read.await;
        let keep = if answer.is_ok() { keep } else { Duration::ZERO };
        let expires = Instant::now() + keep;
        *kept = Some(Kept {
            expires,
            answer: answer.clone(),
        });
        answer
    }

    pub fn forget(&self, node: i64) {
        self.lock().retain(|(id, _), _| *id != node);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Key, Slot<E>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(cache: &Cache<()>, node: i64, keep: u64, text: &'static str) -> Bytes {
        let answer = async { Ok(Bytes::from_static(text.as_bytes())) };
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
