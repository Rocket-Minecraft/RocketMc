//! Chat line formatting with safe handling of player-typed colour codes.
//!
//! ```rust,ignore
//! let fmt = ChatFormat::new("{prefix}&f{name}&7: &f{message}");
//! let line = fmt.render("Steve", "&chello", &[("prefix", "&c[Admin] ")], player_may_use_colors);
//! server.broadcast_message(&line);
//! ```

use crate::messages::render;

/// Removes `&x` colour/format codes from player-typed text.
#[must_use]
pub fn strip_ampersand_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&'
            && chars
                .peek()
                .is_some_and(|n| n.is_ascii_hexdigit() || "klmnorKLMNOR".contains(*n))
        {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// Whether the text is empty or only whitespace (useful to drop empty chat messages).
#[must_use]
pub fn is_blank(input: &str) -> bool {
    input.trim().is_empty()
}

/// A chat template using `{name}`, `{message}` and any extra variables.
#[derive(Debug, Clone)]
pub struct ChatFormat {
    template: String,
}

impl ChatFormat {
    /// Creates a format from a template.
    #[must_use]
    pub fn new(template: impl Into<String>) -> Self {
        Self {
            template: template.into(),
        }
    }

    /// Renders a line. When `allow_colors` is false any `&` codes in `message` are removed.
    #[must_use]
    pub fn render(
        &self,
        name: &str,
        message: &str,
        extra: &[(&str, &str)],
        allow_colors: bool,
    ) -> String {
        let clean;
        let message = if allow_colors {
            message
        } else {
            clean = strip_ampersand_codes(message);
            clean.as_str()
        };
        let mut vars: Vec<(&str, &str)> = vec![("name", name), ("message", message)];
        vars.extend_from_slice(extra);
        render(&self.template, &vars)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_player_codes_only_when_disallowed() {
        let f = ChatFormat::new("{prefix}{name}: {message}");
        assert_eq!(
            f.render("A", "&chi &lthere", &[("prefix", "&7")], false),
            "&7A: hi there"
        );
        assert_eq!(f.render("A", "&chi", &[("prefix", "")], true), "A: &chi");
        assert_eq!(
            strip_ampersand_codes("tom&jerry & more &zz"),
            "tom&jerry & more &zz"
        );
        assert!(is_blank("  "));
    }
}
