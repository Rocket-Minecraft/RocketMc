//! Tick / duration helpers for plugin authors.
//!
//! Minecraft runs at 20 ticks per second, so plugin code constantly converts
//! between ticks and wall-clock time. This module does that, and also parses
//! and formats human-friendly durations such as `1h30m` that are handy in
//! plugin configs and command arguments.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::time;
//!
//! let ticks = time::parse_ticks("1m30s")?; // 1800
//! let text = time::format_ticks(ticks); // "1m 30s"
//! ```

use std::{fmt, time::Duration};

/// Number of server ticks in one second at the default tick rate.
pub const TICKS_PER_SECOND: u64 = 20;

/// Milliseconds represented by a single tick at the default tick rate.
pub const MILLIS_PER_TICK: u64 = 1000 / TICKS_PER_SECOND;

const SECONDS_PER_MINUTE: u64 = 60;
const SECONDS_PER_HOUR: u64 = 60 * SECONDS_PER_MINUTE;
const SECONDS_PER_DAY: u64 = 24 * SECONDS_PER_HOUR;

/// Converts seconds to ticks, saturating on overflow.
#[must_use]
pub const fn seconds_to_ticks(seconds: u64) -> u64 {
    seconds.saturating_mul(TICKS_PER_SECOND)
}

/// Converts minutes to ticks, saturating on overflow.
#[must_use]
pub const fn minutes_to_ticks(minutes: u64) -> u64 {
    seconds_to_ticks(minutes.saturating_mul(SECONDS_PER_MINUTE))
}

/// Converts ticks to whole seconds (rounded down).
#[must_use]
pub const fn ticks_to_seconds(ticks: u64) -> u64 {
    ticks / TICKS_PER_SECOND
}

/// Converts a [`Duration`] to ticks (rounded down), saturating on overflow.
#[must_use]
pub fn duration_to_ticks(duration: Duration) -> u64 {
    let millis = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    millis / MILLIS_PER_TICK
}

/// Converts a tick count to a [`Duration`].
#[must_use]
pub const fn ticks_to_duration(ticks: u64) -> Duration {
    Duration::from_millis(ticks.saturating_mul(MILLIS_PER_TICK))
}

/// Error returned when a duration string cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseDurationError {
    /// The input was empty or only whitespace.
    Empty,
    /// A number was missing before a unit, e.g. `"h"`.
    MissingNumber,
    /// A number was not followed by a unit, e.g. `"30"`.
    MissingUnit,
    /// The unit is not one of `d`, `h`, `m`, `s`, `t`.
    UnknownUnit(String),
    /// The total is too large to represent.
    Overflow,
}

impl fmt::Display for ParseDurationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("duration is empty"),
            Self::MissingNumber => f.write_str("a unit is missing its number"),
            Self::MissingUnit => f.write_str("a number is missing its unit (d, h, m, s or t)"),
            Self::UnknownUnit(unit) => {
                write!(f, "unknown duration unit `{unit}` (use d, h, m, s or t)")
            }
            Self::Overflow => f.write_str("duration is too large"),
        }
    }
}

impl std::error::Error for ParseDurationError {}

/// Parses a compound duration such as `"1d"`, `"2h30m"`, `"45s"` or `"10t"`
/// into ticks.
///
/// Supported units: `d` (days), `h` (hours), `m` (minutes), `s` (seconds) and
/// `t` (ticks). Whitespace between parts is ignored and units are
/// case-insensitive.
///
/// # Errors
/// Returns a [`ParseDurationError`] when the text is empty, malformed, uses an
/// unknown unit or does not fit in a `u64`.
pub fn parse_ticks(input: &str) -> Result<u64, ParseDurationError> {
    let mut total: u64 = 0;
    let mut chars = input.chars().filter(|c| !c.is_whitespace()).peekable();
    if chars.peek().is_none() {
        return Err(ParseDurationError::Empty);
    }

    while chars.peek().is_some() {
        let mut number: Option<u64> = None;
        while let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
            chars.next();
            number = Some(
                number
                    .unwrap_or(0)
                    .checked_mul(10)
                    .and_then(|n| n.checked_add(u64::from(digit)))
                    .ok_or(ParseDurationError::Overflow)?,
            );
        }

        let mut unit = String::new();
        while let Some(c) = chars.peek().copied().filter(|c| !c.is_ascii_digit()) {
            unit.push(c);
            chars.next();
        }

        let Some(number) = number else {
            return Err(ParseDurationError::MissingNumber);
        };
        if unit.is_empty() {
            return Err(ParseDurationError::MissingUnit);
        }

        let ticks = match unit.to_ascii_lowercase().as_str() {
            "d" => number.checked_mul(SECONDS_PER_DAY * TICKS_PER_SECOND),
            "h" => number.checked_mul(SECONDS_PER_HOUR * TICKS_PER_SECOND),
            "m" => number.checked_mul(SECONDS_PER_MINUTE * TICKS_PER_SECOND),
            "s" => number.checked_mul(TICKS_PER_SECOND),
            "t" => Some(number),
            _ => return Err(ParseDurationError::UnknownUnit(unit)),
        }
        .ok_or(ParseDurationError::Overflow)?;

        total = total
            .checked_add(ticks)
            .ok_or(ParseDurationError::Overflow)?;
    }

    Ok(total)
}

/// Parses a compound duration string into a [`Duration`].
///
/// See [`parse_ticks`] for the accepted syntax.
///
/// # Errors
/// Returns a [`ParseDurationError`] for invalid input.
pub fn parse_duration(input: &str) -> Result<Duration, ParseDurationError> {
    parse_ticks(input).map(ticks_to_duration)
}

/// Formats a [`Duration`] as `"1d 2h 3m 4s"`, dropping zero-valued parts.
///
/// Anything under one second is shown as `"0s"`.
#[must_use]
pub fn format_duration(duration: Duration) -> String {
    let mut remaining = duration.as_secs();
    let mut parts = Vec::new();
    for (unit, size) in [
        ("d", SECONDS_PER_DAY),
        ("h", SECONDS_PER_HOUR),
        ("m", SECONDS_PER_MINUTE),
        ("s", 1),
    ] {
        let value = remaining / size;
        remaining %= size;
        if value > 0 {
            parts.push(format!("{value}{unit}"));
        }
    }
    if parts.is_empty() {
        "0s".to_string()
    } else {
        parts.join(" ")
    }
}

/// Formats a tick count as a human-readable duration, see [`format_duration`].
#[must_use]
pub fn format_ticks(ticks: u64) -> String {
    format_duration(ticks_to_duration(ticks))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_between_ticks_and_time() {
        assert_eq!(seconds_to_ticks(3), 60);
        assert_eq!(minutes_to_ticks(2), 2400);
        assert_eq!(ticks_to_seconds(45), 2);
        assert_eq!(duration_to_ticks(Duration::from_millis(1234)), 24);
        assert_eq!(ticks_to_duration(40), Duration::from_secs(2));
        assert_eq!(seconds_to_ticks(u64::MAX), u64::MAX);
    }

    #[test]
    fn parses_compound_durations() {
        assert_eq!(parse_ticks("1s"), Ok(20));
        assert_eq!(parse_ticks("1m30s"), Ok(1800));
        assert_eq!(parse_ticks("2H 5t"), Ok(2 * 3600 * 20 + 5));
        assert_eq!(parse_ticks("1d"), Ok(86_400 * 20));
        assert_eq!(parse_duration("90s"), Ok(Duration::from_secs(90)));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse_ticks(""), Err(ParseDurationError::Empty));
        assert_eq!(parse_ticks("  "), Err(ParseDurationError::Empty));
        assert_eq!(parse_ticks("30"), Err(ParseDurationError::MissingUnit));
        assert_eq!(parse_ticks("h"), Err(ParseDurationError::MissingNumber));
        assert_eq!(
            parse_ticks("5x"),
            Err(ParseDurationError::UnknownUnit("x".to_string()))
        );
        assert_eq!(
            parse_ticks("99999999999999999999s"),
            Err(ParseDurationError::Overflow)
        );
        assert_eq!(
            parse_ticks("999999999999999999d"),
            Err(ParseDurationError::Overflow)
        );
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format_duration(Duration::from_secs(0)), "0s");
        assert_eq!(format_duration(Duration::from_secs(3725)), "1h 2m 5s");
        assert_eq!(format_duration(Duration::from_secs(90_061)), "1d 1h 1m 1s");
        assert_eq!(format_ticks(1800), "1m 30s");
    }
}
