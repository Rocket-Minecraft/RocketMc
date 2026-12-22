//! Small text-formatting helpers for scoreboards, chat and GUIs.

/// Renders a progress bar such as `||||||....` for `fraction` (clamped to `0..=1`).
#[must_use]
pub fn progress_bar(fraction: f64, width: usize, filled: char, empty: char) -> String {
    let f = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let done = ((f * width as f64).round() as usize).min(width);
    let mut s = String::with_capacity(width);
    s.extend(std::iter::repeat_n(filled, done));
    s.extend(std::iter::repeat_n(empty, width - done));
    s
}

/// Formats an integer with thousands separators: `1234567` -> `1,234,567`.
#[must_use]
pub fn with_commas(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if n < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Formats a number compactly: `1500` -> `1.5K`, `2_300_000` -> `2.3M`.
#[must_use]
pub fn compact(n: f64) -> String {
    if !n.is_finite() {
        return n.to_string();
    }
    let abs = n.abs();
    let (div, suffix) = if abs >= 1e12 {
        (1e12, "T")
    } else if abs >= 1e9 {
        (1e9, "B")
    } else if abs >= 1e6 {
        (1e6, "M")
    } else if abs >= 1e3 {
        (1e3, "K")
    } else {
        return if n.fract() == 0.0 {
            format!("{n:.0}")
        } else {
            format!("{n:.1}")
        };
    };
    let s = format!("{:.1}", n / div);
    format!("{}{suffix}", s.strip_suffix(".0").unwrap_or(&s))
}

/// English ordinal: `1` -> `1st`, `12` -> `12th`, `23` -> `23rd`.
#[must_use]
pub fn ordinal(n: u64) -> String {
    let suffix = match (n % 100, n % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// Turns `diamond_sword` or `DIAMOND SWORD` into `Diamond Sword`.
#[must_use]
pub fn title_case(input: &str) -> String {
    input
        .split(|c: char| c == '_' || c == ' ')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map_or_else(String::new, |first| {
                first
                    .to_uppercase()
                    .chain(chars.flat_map(char::to_lowercase))
                    .collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Truncates to at most `max` characters, ending with `...` when shortened.
#[must_use]
pub fn truncate(input: &str, max: usize) -> String {
    if input.chars().count() <= max {
        return input.to_string();
    }
    if max <= 3 {
        return input.chars().take(max).collect();
    }
    let mut s: String = input.chars().take(max - 3).collect();
    s.push_str("...");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting() {
        assert_eq!(progress_bar(0.5, 10, '#', '-'), "#####-----");
        assert_eq!(with_commas(1_234_567), "1,234,567");
        assert_eq!(with_commas(-999), "-999");
        assert_eq!(with_commas(1000), "1,000");
        assert_eq!(compact(1500.0), "1.5K");
        assert_eq!(compact(2_000_000.0), "2M");
        assert_eq!(ordinal(1), "1st");
        assert_eq!(ordinal(12), "12th");
        assert_eq!(ordinal(23), "23rd");
        assert_eq!(title_case("diamond_SWORD"), "Diamond Sword");
        assert_eq!(truncate("abcdefgh", 6), "abc...");
    }
}
