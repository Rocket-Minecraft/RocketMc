//! A small thread-safe cooldown tracker for commands, abilities and items.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::cooldown::Cooldowns;
//! use std::time::Duration;
//!
//! static HOME_COOLDOWN: LazyLock<Cooldowns<String>> = LazyLock::new(Cooldowns::new);
//!
//! match HOME_COOLDOWN.try_use(player_name, Duration::from_secs(30)) {
//!     Ok(()) => { /* allowed */ }
//!     Err(left) => { /* tell the player to wait `left` */ }
//! }
//! ```

use std::{
    collections::HashMap,
    hash::Hash,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Tracks when each key may next be used.
#[derive(Debug)]
pub struct Cooldowns<K> {
    ready_at: Mutex<HashMap<K, Instant>>,
}

impl<K> Default for Cooldowns<K> {
    fn default() -> Self {
        Self {
            ready_at: Mutex::new(HashMap::new()),
        }
    }
}

impl<K: Eq + Hash + Clone> Cooldowns<K> {
    /// Creates an empty tracker.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<K, Instant>> {
        self.ready_at.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Starts the cooldown for `key` if it is not already running.
    ///
    /// Returns `Ok(())` and starts a `cooldown` long timer when the key is ready,
    /// otherwise `Err(remaining)` and leaves the running timer untouched.
    ///
    /// # Errors
    /// Returns the remaining time when the key is still on cooldown.
    pub fn try_use(&self, key: K, cooldown: Duration) -> Result<(), Duration> {
        self.try_use_at(key, cooldown, Instant::now())
    }

    pub(crate) fn try_use_at(
        &self,
        key: K,
        cooldown: Duration,
        now: Instant,
    ) -> Result<(), Duration> {
        let mut map = self.lock();
        if let Some(ready) = map.get(&key)
            && *ready > now
        {
            return Err(*ready - now);
        }
        map.insert(key, now + cooldown);
        Ok(())
    }

    /// Time left on the cooldown for `key`, if any.
    #[must_use]
    pub fn remaining(&self, key: &K) -> Option<Duration> {
        self.remaining_at(key, Instant::now())
    }

    pub(crate) fn remaining_at(&self, key: &K, now: Instant) -> Option<Duration> {
        self.lock()
            .get(key)
            .and_then(|ready| ready.checked_duration_since(now))
            .filter(|left| !left.is_zero())
    }

    /// Whether `key` is currently cooling down.
    #[must_use]
    pub fn is_on_cooldown(&self, key: &K) -> bool {
        self.remaining(key).is_some()
    }

    /// Ends the cooldown for `key` early.
    pub fn reset(&self, key: &K) {
        self.lock().remove(key);
    }

    /// Ends every cooldown.
    pub fn clear(&self) {
        self.lock().clear();
    }

    /// Drops finished entries; call occasionally if keys are many and short lived.
    pub fn purge_expired(&self) {
        let now = Instant::now();
        self.lock().retain(|_, ready| *ready > now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_until_expired() {
        let cooldowns = Cooldowns::new();
        let t0 = Instant::now();
        let ten = Duration::from_secs(10);
        assert_eq!(cooldowns.try_use_at("a", ten, t0), Ok(()));
        assert_eq!(
            cooldowns.try_use_at("a", ten, t0 + Duration::from_secs(4)),
            Err(Duration::from_secs(6))
        );
        assert_eq!(
            cooldowns.remaining_at(&"a", t0 + Duration::from_secs(4)),
            Some(Duration::from_secs(6))
        );
        assert_eq!(
            cooldowns.try_use_at("a", ten, t0 + Duration::from_secs(10)),
            Ok(())
        );
    }

    #[test]
    fn keys_are_independent_and_reset_works() {
        let cooldowns = Cooldowns::new();
        let t0 = Instant::now();
        let ten = Duration::from_secs(10);
        cooldowns.try_use_at(1, ten, t0).unwrap();
        assert_eq!(cooldowns.try_use_at(2, ten, t0), Ok(()));
        cooldowns.reset(&1);
        assert_eq!(cooldowns.try_use_at(1, ten, t0), Ok(()));
        cooldowns.clear();
        assert_eq!(cooldowns.remaining_at(&1, t0), None);
    }
}
