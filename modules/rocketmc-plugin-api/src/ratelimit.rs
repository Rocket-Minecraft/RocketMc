//! Sliding-window rate limiter (chat spam, command spam, per-player action limits).
//!
//! ```rust,ignore
//! static CHAT: RateLimiter<String> = RateLimiter::new();
//! if !CHAT.allow(player.get_name(), 3, Duration::from_secs(5)) { /* cancel */ }
//! ```

use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// Allows at most `max` events per `window` for each key.
pub struct RateLimiter<K> {
    events: Mutex<Option<HashMap<K, VecDeque<Instant>>>>,
}

impl<K: Eq + Hash> Default for RateLimiter<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Eq + Hash> RateLimiter<K> {
    /// Creates a limiter (usable in a `static`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            events: Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<HashMap<K, VecDeque<Instant>>>> {
        let mut guard = self.events.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(HashMap::new());
        }
        guard
    }

    /// Records an event if allowed. Returns `false` (and records nothing) when `key` has
    /// already used `max` events within `window`.
    pub fn allow(&self, key: K, max: usize, window: Duration) -> bool {
        let now = Instant::now();
        let mut guard = self.lock();
        let Some(map) = guard.as_mut() else {
            return true;
        };
        let queue = map.entry(key).or_default();
        while queue
            .front()
            .is_some_and(|t| now.duration_since(*t) >= window)
        {
            queue.pop_front();
        }
        if queue.len() >= max {
            return false;
        }
        queue.push_back(now);
        true
    }

    /// Forgets a key (for example when a player leaves).
    pub fn reset(&self, key: &K) {
        if let Some(map) = self.lock().as_mut() {
            map.remove(key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_after_max_then_recovers() {
        let rl: RateLimiter<&str> = RateLimiter::new();
        let w = Duration::from_millis(40);
        assert!(rl.allow("a", 2, w));
        assert!(rl.allow("a", 2, w));
        assert!(!rl.allow("a", 2, w));
        assert!(rl.allow("b", 2, w));
        std::thread::sleep(Duration::from_millis(60));
        assert!(rl.allow("a", 2, w));
        rl.reset(&"a");
        assert!(rl.allow("a", 1, w));
    }
}
