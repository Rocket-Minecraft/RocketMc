//! Tick-driven text animations for titles, action bars, sidebars and boss bars.
//!
//! All functions are pure: pass the current tick and get the frame text back.

use crate::messages::strip_color_codes;

/// Picks the frame to show at `tick`, advancing every `ticks_per_frame`.
#[must_use]
pub fn cycle<'a>(frames: &'a [String], tick: u64, ticks_per_frame: u64) -> Option<&'a str> {
    if frames.is_empty() {
        return None;
    }
    let index = (tick / ticks_per_frame.max(1)) % frames.len() as u64;
    frames.get(index as usize).map(String::as_str)
}

/// Marquee: a `width`-character window over `text` that scrolls one char per call step.
#[must_use]
pub fn scroll(text: &str, width: usize, step: usize) -> String {
    let plain = strip_color_codes(text);
    let chars: Vec<char> = plain.chars().collect();
    if width == 0 || chars.is_empty() {
        return String::new();
    }
    if chars.len() <= width {
        return plain;
    }
    let mut padded = chars;
    padded.extend(std::iter::repeat_n(' ', 3));
    let len = padded.len();
    (0..width).map(|i| padded[(step + i) % len]).collect()
}

/// Typewriter: the first `step` characters of `text` (never splits UTF-8).
#[must_use]
pub fn typewriter(text: &str, step: usize) -> String {
    text.chars().take(step).collect()
}

/// Colours `text` with a moving rainbow using `&` codes.
#[must_use]
pub fn rainbow(text: &str, offset: usize) -> String {
    const COLORS: [char; 6] = ['c', '6', 'e', 'a', 'b', 'd'];
    let mut out = String::new();
    for (i, ch) in strip_color_codes(text).chars().enumerate() {
        if ch == ' ' {
            out.push(ch);
        } else {
            out.push('&');
            out.push(COLORS[(i + offset) % COLORS.len()]);
            out.push(ch);
        }
    }
    out
}

/// Alternates between two colour codes every `ticks_per_flash` ticks.
#[must_use]
pub fn flash(text: &str, tick: u64, ticks_per_flash: u64, a: char, b: char) -> String {
    let code = if (tick / ticks_per_flash.max(1)) % 2 == 0 {
        a
    } else {
        b
    };
    format!("&{code}{text}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_cycle() {
        let f = vec!["a".to_string(), "b".to_string()];
        assert_eq!(cycle(&f, 0, 5), Some("a"));
        assert_eq!(cycle(&f, 5, 5), Some("b"));
        assert_eq!(cycle(&f, 10, 5), Some("a"));
        assert_eq!(cycle(&[], 1, 1), None);
    }

    #[test]
    fn scroll_and_typewriter() {
        assert_eq!(scroll("abcdef", 3, 0), "abc");
        assert_eq!(scroll("abcdef", 3, 4), "ef ");
        assert_eq!(scroll("ab", 5, 9), "ab");
        assert_eq!(typewriter("héllo", 2), "hé");
    }

    #[test]
    fn rainbow_skips_spaces() {
        assert_eq!(rainbow("a b", 0), "&ca &eb");
        assert_eq!(flash("x", 0, 5, 'a', 'c'), "&ax");
        assert_eq!(flash("x", 5, 5, 'a', 'c'), "&cx");
    }
}
