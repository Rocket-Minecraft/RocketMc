//! Simple chat moderation: banned words (with leetspeak folding), caps and repeats.
//!
//! ```rust,ignore
//! let filter = ChatFilter::new(["badword"]).max_caps_ratio(0.7);
//! match filter.check("HELLO EVERYONE", Some("hello everyone")) {
//!     Ok(()) => {}
//!     Err(reason) => player.send_message(&format!("&c{reason}")),
//! }
//! ```

use std::fmt;

/// Why a message was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterReason {
    /// Contains a banned word.
    BannedWord(String),
    /// Too many capital letters.
    TooManyCaps,
    /// Same as the previous message.
    Repeat,
    /// Empty after trimming.
    Empty,
}

impl fmt::Display for FilterReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BannedWord(_) => write!(f, "Please keep the chat clean."),
            Self::TooManyCaps => write!(f, "Please don't shout."),
            Self::Repeat => write!(f, "Please don't repeat yourself."),
            Self::Empty => write!(f, "Empty message."),
        }
    }
}

/// Configurable chat filter.
#[derive(Debug, Clone)]
pub struct ChatFilter {
    banned: Vec<String>,
    caps_ratio: f64,
    caps_min_letters: usize,
}

/// Lower-cases and folds common character substitutions (`@`→a, `0`→o, ...).
#[must_use]
pub fn fold(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '@' | '4' => 'a',
            '0' => 'o',
            '1' | '!' | '|' => 'i',
            '3' => 'e',
            '$' | '5' => 's',
            '7' | '+' => 't',
            other => other.to_ascii_lowercase(),
        })
        .collect()
}

impl ChatFilter {
    /// Creates a filter with banned words (matched as substrings after folding).
    pub fn new<I, S>(banned: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        Self {
            banned: banned
                .into_iter()
                .map(|w| fold(w.as_ref()))
                .filter(|w| !w.is_empty())
                .collect(),
            caps_ratio: 0.7,
            caps_min_letters: 8,
        }
    }

    /// Sets the fraction of upper-case letters that counts as shouting (default 0.7).
    #[must_use]
    pub fn max_caps_ratio(mut self, ratio: f64) -> Self {
        self.caps_ratio = ratio;
        self
    }

    /// Messages with fewer letters than this are never flagged for caps (default 8).
    #[must_use]
    pub fn caps_min_letters(mut self, n: usize) -> Self {
        self.caps_min_letters = n;
        self
    }

    /// Checks a message; `previous` is the same player's last message, if any.
    ///
    /// # Errors
    /// The first [`FilterReason`] that applies.
    pub fn check(&self, message: &str, previous: Option<&str>) -> Result<(), FilterReason> {
        let trimmed = message.trim();
        if trimmed.is_empty() {
            return Err(FilterReason::Empty);
        }
        let folded = fold(trimmed);
        if let Some(word) = self.banned.iter().find(|w| folded.contains(w.as_str())) {
            return Err(FilterReason::BannedWord(word.clone()));
        }
        let letters = trimmed.chars().filter(|c| c.is_alphabetic()).count();
        if letters >= self.caps_min_letters {
            let upper = trimmed.chars().filter(|c| c.is_uppercase()).count();
            if upper as f64 / letters as f64 > self.caps_ratio {
                return Err(FilterReason::TooManyCaps);
            }
        }
        if previous.is_some_and(|p| p.trim().eq_ignore_ascii_case(trimmed)) {
            return Err(FilterReason::Repeat);
        }
        Ok(())
    }

    /// Replaces banned words with `*` (case-insensitive, exact text positions kept for
    /// plain ASCII messages; folded matches in other text are left untouched).
    #[must_use]
    pub fn censor(&self, message: &str) -> String {
        let chars: Vec<char> = message.chars().collect();
        let folded: Vec<char> = chars
            .iter()
            .map(|c| fold(&c.to_string()).chars().next().unwrap_or(*c))
            .collect();
        let mut hide = vec![false; chars.len()];
        for word in &self.banned {
            let w: Vec<char> = word.chars().collect();
            if w.len() > folded.len() {
                continue;
            }
            for start in 0..=folded.len() - w.len() {
                if folded[start..start + w.len()] == w[..] {
                    hide[start..start + w.len()]
                        .iter_mut()
                        .for_each(|h| *h = true);
                }
            }
        }
        chars
            .iter()
            .zip(hide)
            .map(|(c, h)| if h { '*' } else { *c })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_each_reason() {
        let f = ChatFilter::new(["badword"]);
        assert!(matches!(
            f.check("you b@dw0rd", None),
            Err(FilterReason::BannedWord(_))
        ));
        assert_eq!(
            f.check("HELLO EVERYONE HERE", None),
            Err(FilterReason::TooManyCaps)
        );
        assert_eq!(f.check("HI", None), Ok(()));
        assert_eq!(f.check("same", Some("SAME")), Err(FilterReason::Repeat));
        assert_eq!(f.check("   ", None), Err(FilterReason::Empty));
        assert_eq!(f.check("hello there", Some("bye")), Ok(()));
    }

    #[test]
    fn censors_in_place() {
        let f = ChatFilter::new(["bad"]);
        assert_eq!(f.censor("a BAD b@d day"), "a *** *** day");
    }
}
