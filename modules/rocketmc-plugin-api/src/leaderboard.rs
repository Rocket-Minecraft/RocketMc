//! Sorted score tables ("top 10 richest", "most kills") with ready-made chat lines.
//!
//! ```rust,ignore
//! let mut lb = Leaderboard::new();
//! lb.add("Steve", 10);
//! lb.set("Alex", 25);
//! for line in lb.render("&6Top Players", 10) { player.send_message(&line); }
//! ```

use crate::textutil::{ordinal, with_commas};

/// A set of named scores, ranked highest first.
#[derive(Debug, Clone, Default)]
pub struct Leaderboard {
    scores: Vec<(String, i64)>,
}

impl Leaderboard {
    /// Creates an empty leaderboard.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds a leaderboard from `(name, score)` pairs.
    pub fn from_pairs<I, S>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (S, i64)>,
        S: Into<String>,
    {
        let mut lb = Self::new();
        for (name, score) in pairs {
            lb.set(name, score);
        }
        lb
    }

    /// Number of entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.scores.len()
    }

    /// Whether there are no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.scores.is_empty()
    }

    /// Sets a score (case-insensitive name match keeps the original spelling).
    pub fn set(&mut self, name: impl Into<String>, score: i64) {
        let name = name.into();
        match self
            .scores
            .iter_mut()
            .find(|(n, _)| n.eq_ignore_ascii_case(&name))
        {
            Some(entry) => entry.1 = score,
            None => self.scores.push((name, score)),
        }
    }

    /// Adds `delta` to a score (starting from 0) and returns the new value.
    pub fn add(&mut self, name: impl Into<String>, delta: i64) -> i64 {
        let name = name.into();
        let next = self.get(&name).unwrap_or(0).saturating_add(delta);
        self.set(name, next);
        next
    }

    /// Current score of `name`.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<i64> {
        self.scores
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|e| e.1)
    }

    /// Removes an entry.
    pub fn remove(&mut self, name: &str) -> bool {
        let before = self.scores.len();
        self.scores.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
        before != self.scores.len()
    }

    /// The best `n` entries, highest score first (ties by name).
    #[must_use]
    pub fn top(&self, n: usize) -> Vec<(String, i64)> {
        let mut sorted = self.scores.clone();
        sorted.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase()))
        });
        sorted.truncate(n);
        sorted
    }

    /// 1-based rank of `name`, if present.
    #[must_use]
    pub fn rank_of(&self, name: &str) -> Option<usize> {
        self.top(usize::MAX)
            .iter()
            .position(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|i| i + 1)
    }

    /// Chat lines: a title followed by `#1 Name - score`.
    #[must_use]
    pub fn render(&self, title: &str, n: usize) -> Vec<String> {
        let mut lines = vec![title.to_string()];
        for (i, (name, score)) in self.top(n).into_iter().enumerate() {
            let color = match i {
                0 => "&6",
                1 => "&f",
                2 => "&c",
                _ => "&7",
            };
            lines.push(format!(
                "{color}{} &e{name} &8- &a{}",
                ordinal(i as u64 + 1),
                with_commas(score)
            ));
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_and_updates() {
        let mut lb = Leaderboard::from_pairs([("a", 5), ("b", 9), ("c", 1)]);
        assert_eq!(lb.top(2), vec![("b".to_string(), 9), ("a".to_string(), 5)]);
        assert_eq!(lb.add("C", 10), 11);
        assert_eq!(lb.rank_of("c"), Some(1));
        assert!(lb.remove("A"));
        assert_eq!(lb.len(), 2);
        assert_eq!(lb.render("t", 5).len(), 3);
    }
}
