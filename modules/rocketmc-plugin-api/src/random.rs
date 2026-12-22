//! A small seedable random generator and weighted loot tables.
//!
//! The generator is deterministic for a given seed (useful for reproducible minigames and
//! tests) and is **not** cryptographically secure.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::random::{Rng, WeightedTable};
//!
//! let mut rng = Rng::new(world_seed);
//! let table = WeightedTable::new(vec![("common", 70), ("rare", 25), ("epic", 5)]);
//! let drop = table.pick(&mut rng);
//! ```

/// `xorshift64*` generator seeded through `splitmix64`.
#[derive(Debug, Clone)]
pub struct Rng {
    state: u64,
}

impl Rng {
    /// Creates a generator from any seed (including 0).
    #[must_use]
    pub fn new(seed: u64) -> Self {
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        Self {
            state: if z == 0 { 0x2545_F491_4F6C_DD1D } else { z },
        }
    }

    /// Next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform float in `[0, 1)`.
    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// Uniform integer in `[0, bound)`. Returns 0 when `bound` is 0.
    pub fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            return 0;
        }
        // Rejection sampling removes modulo bias.
        let zone = u64::MAX - (u64::MAX % bound);
        loop {
            let v = self.next_u64();
            if v < zone {
                return v % bound;
            }
        }
    }

    /// Uniform integer in `[min, max]` (the bounds may be given in either order).
    pub fn range(&mut self, min: i64, max: i64) -> i64 {
        let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
        let span = (i128::from(hi) - i128::from(lo) + 1) as u128;
        if span > u128::from(u64::MAX) {
            return lo.wrapping_add(self.next_u64() as i64);
        }
        lo.wrapping_add(self.below(span as u64) as i64)
    }

    /// `true` with probability `p` (clamped to `0..=1`).
    pub fn chance(&mut self, p: f64) -> bool {
        self.next_f64() < p.clamp(0.0, 1.0)
    }

    /// A random element of `items`, or `None` when empty.
    pub fn choose<'a, T>(&mut self, items: &'a [T]) -> Option<&'a T> {
        if items.is_empty() {
            None
        } else {
            items.get(self.below(items.len() as u64) as usize)
        }
    }

    /// Fisher-Yates shuffle in place.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            items.swap(i, j);
        }
    }
}

/// A table of values picked proportionally to integer weights.
#[derive(Debug, Clone)]
pub struct WeightedTable<T> {
    entries: Vec<(T, u32)>,
    total: u64,
}

impl<T> WeightedTable<T> {
    /// Builds a table. Entries with weight 0 are never picked.
    #[must_use]
    pub fn new(entries: Vec<(T, u32)>) -> Self {
        let total = entries.iter().map(|(_, w)| u64::from(*w)).sum();
        Self { entries, total }
    }

    /// Whether nothing can be picked.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.total == 0
    }

    /// Picks one value, or `None` when the table has no weight.
    pub fn pick(&self, rng: &mut Rng) -> Option<&T> {
        if self.total == 0 {
            return None;
        }
        let mut roll = rng.below(self.total);
        for (value, weight) in &self.entries {
            let w = u64::from(*weight);
            if roll < w {
                return Some(value);
            }
            roll -= w;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_and_in_range() {
        let (mut a, mut b) = (Rng::new(7), Rng::new(7));
        for _ in 0..100 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        let mut r = Rng::new(0);
        for _ in 0..1000 {
            let v = r.range(-3, 3);
            assert!((-3..=3).contains(&v));
            let f = r.next_f64();
            assert!((0.0..1.0).contains(&f));
        }
    }

    #[test]
    fn weighted_table_skips_zero_weight() {
        let t = WeightedTable::new(vec![("never", 0), ("always", 5)]);
        let mut r = Rng::new(1);
        for _ in 0..50 {
            assert_eq!(t.pick(&mut r), Some(&"always"));
        }
        assert!(WeightedTable::<u8>::new(vec![]).pick(&mut r).is_none());
    }

    #[test]
    fn shuffle_keeps_elements() {
        let mut v: Vec<u32> = (0..20).collect();
        Rng::new(3).shuffle(&mut v);
        v.sort_unstable();
        assert_eq!(v, (0..20).collect::<Vec<_>>());
    }
}
