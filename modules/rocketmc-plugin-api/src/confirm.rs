//! "Are you sure? Type /confirm" helper with automatic expiry.
//!
//! ```rust,ignore
//! static PENDING: Confirmations<String, u32> = Confirmations::new();
//! PENDING.request("steve".into(), 500, Duration::from_secs(15));
//! if let Some(price) = PENDING.confirm(&"steve".to_string()) { /* do it */ }
//! ```

use std::{
    collections::HashMap,
    hash::Hash,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// Pending confirmations keyed by `K` (e.g. player name) carrying a payload `V`.
pub struct Confirmations<K, V> {
    pending: Mutex<Option<HashMap<K, (V, Instant)>>>,
}

impl<K: Eq + Hash, V> Default for Confirmations<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Eq + Hash, V> Confirmations<K, V> {
    /// Creates an empty set (usable in a `static`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pending: Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<HashMap<K, (V, Instant)>>> {
        let mut guard = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(HashMap::new());
        }
        guard
    }

    /// Stores a pending action for `key`, replacing any earlier one.
    pub fn request(&self, key: K, value: V, ttl: Duration) {
        if let Some(map) = self.lock().as_mut() {
            map.insert(key, (value, Instant::now() + ttl));
        }
    }

    /// Takes the pending action if it has not expired.
    pub fn confirm(&self, key: &K) -> Option<V> {
        let mut guard = self.lock();
        let (value, deadline) = guard.as_mut()?.remove(key)?;
        (Instant::now() <= deadline).then_some(value)
    }

    /// Cancels a pending action; returns whether one was waiting.
    pub fn cancel(&self, key: &K) -> bool {
        self.lock()
            .as_mut()
            .is_some_and(|m| m.remove(key).is_some())
    }

    /// Whether `key` has a non-expired pending action.
    pub fn is_pending(&self, key: &K) -> bool {
        self.lock()
            .as_ref()
            .and_then(|m| m.get(key))
            .is_some_and(|(_, d)| Instant::now() <= *d)
    }

    /// Drops expired entries.
    pub fn purge_expired(&self) {
        let now = Instant::now();
        if let Some(map) = self.lock().as_mut() {
            map.retain(|_, (_, d)| now <= *d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_once_then_gone() {
        let c: Confirmations<&str, i32> = Confirmations::new();
        c.request("a", 5, Duration::from_secs(5));
        assert!(c.is_pending(&"a"));
        assert_eq!(c.confirm(&"a"), Some(5));
        assert_eq!(c.confirm(&"a"), None);
    }

    #[test]
    fn expired_is_rejected() {
        let c: Confirmations<&str, i32> = Confirmations::new();
        c.request("a", 5, Duration::ZERO);
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(c.confirm(&"a"), None);
    }
}
