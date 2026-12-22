//! Per-key on/off modes (god mode, vanish, fly, socialspy...).
//!
//! ```rust,ignore
//! static GOD: ToggleSet<String> = ToggleSet::new();
//! let now_on = GOD.toggle(player.get_name());
//! ```

use std::{
    collections::HashSet,
    hash::Hash,
    sync::{Mutex, MutexGuard},
};

/// A thread-safe set of keys that currently have a mode enabled.
pub struct ToggleSet<K> {
    on: Mutex<Option<HashSet<K>>>,
}

impl<K: Eq + Hash + Clone> Default for ToggleSet<K> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Eq + Hash + Clone> ToggleSet<K> {
    /// Creates an empty set (usable in a `static`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            on: Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<HashSet<K>>> {
        let mut guard = self.on.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            *guard = Some(HashSet::new());
        }
        guard
    }

    /// Flips the mode for `key`; returns the new state.
    pub fn toggle(&self, key: K) -> bool {
        let mut guard = self.lock();
        let Some(set) = guard.as_mut() else {
            return false;
        };
        if set.remove(&key) {
            false
        } else {
            set.insert(key);
            true
        }
    }

    /// Sets the mode explicitly.
    pub fn set(&self, key: K, enabled: bool) {
        if let Some(set) = self.lock().as_mut() {
            if enabled {
                set.insert(key);
            } else {
                set.remove(&key);
            }
        }
    }

    /// Whether the mode is on for `key`.
    pub fn is_on(&self, key: &K) -> bool {
        self.lock().as_ref().is_some_and(|s| s.contains(key))
    }

    /// Every key that is on.
    pub fn on_keys(&self) -> Vec<K> {
        self.lock()
            .as_ref()
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Turns the mode off for everyone.
    pub fn clear(&self) {
        if let Some(set) = self.lock().as_mut() {
            set.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles() {
        let t: ToggleSet<&str> = ToggleSet::new();
        assert!(t.toggle("a"));
        assert!(t.is_on(&"a"));
        assert!(!t.toggle("a"));
        t.set("b", true);
        assert_eq!(t.on_keys(), vec!["b"]);
        t.clear();
        assert!(!t.is_on(&"b"));
    }
}
