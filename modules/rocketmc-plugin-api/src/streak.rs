//! Daily reward streak logic (pure; you store `last_day` and `streak` yourself, e.g. in
//! [`PlayerData`](crate::playerdata::PlayerData)).
//!
//! ```rust,ignore
//! match streak::claim(last_day, streak::day_index(punish::now_secs()), streak) {
//!     ClaimResult::AlreadyClaimed => { /* come back tomorrow */ }
//!     ClaimResult::Continued(n) | ClaimResult::Started(n) => { /* pay streak::reward(100, 25, 7, n) */ }
//! }
//! ```

const SECONDS_PER_DAY: u64 = 86_400;

/// Outcome of a claim attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimResult {
    /// Already claimed today.
    AlreadyClaimed,
    /// Claimed the day after the last claim; the streak is now this long.
    Continued(u32),
    /// First claim, or the streak was broken; the streak restarts at 1.
    Started(u32),
}

/// UTC day number for a Unix timestamp.
#[must_use]
pub const fn day_index(unix_secs: u64) -> u64 {
    unix_secs / SECONDS_PER_DAY
}

/// Decides what claiming on `today` means given the last claimed day and current streak.
#[must_use]
pub fn claim(last_day: Option<u64>, today: u64, streak: u32) -> ClaimResult {
    match last_day {
        Some(last) if last >= today => ClaimResult::AlreadyClaimed,
        Some(last) if last + 1 == today => ClaimResult::Continued(streak.saturating_add(1)),
        _ => ClaimResult::Started(1),
    }
}

/// Reward for a streak: `base + step * (min(streak, cap) - 1)`.
#[must_use]
pub fn reward(base: u64, step: u64, cap: u32, streak: u32) -> u64 {
    base + step * u64::from(streak.min(cap).saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streak_rules() {
        assert_eq!(claim(None, 10, 0), ClaimResult::Started(1));
        assert_eq!(claim(Some(10), 10, 3), ClaimResult::AlreadyClaimed);
        assert_eq!(claim(Some(9), 10, 3), ClaimResult::Continued(4));
        assert_eq!(claim(Some(7), 10, 3), ClaimResult::Started(1));
        assert_eq!(day_index(86_399), 0);
        assert_eq!(day_index(86_400), 1);
    }

    #[test]
    fn reward_is_capped() {
        assert_eq!(reward(100, 25, 7, 1), 100);
        assert_eq!(reward(100, 25, 7, 3), 150);
        assert_eq!(reward(100, 25, 7, 50), 250);
        assert_eq!(reward(100, 25, 7, 0), 100);
    }
}
