//! Chat message helpers: legacy colour codes, `{placeholder}` templates and a
//! `messages.yml`-style message catalog.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::messages::{message, MessageCatalog};
//!
//! let text = message("&aWelcome, &e{player}&a!", &[("player", "Steve")]);
//! player.send_message(&text);
//! ```

use crate::{config::PluginConfig, text::TextComponent};
use std::collections::BTreeMap;
use toml::Value;

const SECTION: char = '\u{a7}';

fn is_format_code(c: char) -> bool {
    matches!(c, '0'..='9' | 'a'..='f' | 'A'..='F' | 'k'..='o' | 'K'..='O' | 'r' | 'R' | 'x' | 'X')
}

/// Converts `&a`-style codes (using `alt` as the marker) to section-sign codes,
/// including `&#rrggbb` hex colours. Markers not followed by a valid code are kept.
#[must_use]
pub fn translate_color_codes(input: &str, alt: char) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == alt && i + 1 < chars.len() {
            // &#rrggbb
            if chars[i + 1] == '#'
                && i + 7 < chars.len()
                && chars[i + 2..=i + 7].iter().all(char::is_ascii_hexdigit)
            {
                out.push(SECTION);
                out.push('x');
                for h in &chars[i + 2..=i + 7] {
                    out.push(SECTION);
                    out.push(h.to_ascii_lowercase());
                }
                i += 8;
                continue;
            }
            if is_format_code(chars[i + 1]) {
                out.push(SECTION);
                out.push(chars[i + 1].to_ascii_lowercase());
                i += 2;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Removes section-sign colour/format codes (`§a`, `§x§r§r§g§g§b§b`, ...).
#[must_use]
pub fn strip_color_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(c) = chars.next() {
        if c == SECTION {
            chars.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// Replaces `{name}` placeholders using `vars`. Unknown placeholders are left untouched
/// and substituted values are never re-scanned.
#[must_use]
pub fn render(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('}') {
            let key = &after[..end];
            if let Some((_, value)) = vars.iter().find(|(k, _)| *k == key) {
                out.push_str(value);
                rest = &after[end + 1..];
                continue;
            }
        }
        out.push('{');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Builds a [`TextComponent`] from text using `&` colour codes.
#[must_use]
pub fn colorize(input: &str) -> TextComponent {
    TextComponent::from_legacy_string_with_code(input, '&')
}

/// Renders `{placeholders}` and then applies `&` colour codes.
#[must_use]
pub fn message(template: &str, vars: &[(&str, &str)]) -> TextComponent {
    colorize(&render(template, vars))
}

/// A set of named messages, usually loaded from a section of the plugin config.
///
/// ```toml
/// [messages]
/// no-permission = "&cYou can't do that."
/// welcome = "&aWelcome, {player}!"
/// ```
#[derive(Debug, Clone, Default)]
pub struct MessageCatalog {
    messages: BTreeMap<String, String>,
}

fn collect(prefix: &str, value: &Value, out: &mut BTreeMap<String, String>) {
    match value {
        Value::String(s) => {
            out.insert(prefix.to_string(), s.clone());
        }
        Value::Table(table) => {
            for (key, inner) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                collect(&path, inner, out);
            }
        }
        _ => {}
    }
}

impl MessageCatalog {
    /// An empty catalog.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Loads every string below `section` (use `""` for the whole file).
    /// Nested tables become dotted keys (`errors.no-permission`).
    #[must_use]
    pub fn from_config(config: &PluginConfig, section: &str) -> Self {
        let mut messages = BTreeMap::new();
        if section.is_empty() {
            for key in config.keys("") {
                if let Some(value) = config.get(&key) {
                    collect(&key, value, &mut messages);
                }
            }
        } else if let Some(value) = config.get(section) {
            collect("", value, &mut messages);
        }
        Self { messages }
    }

    /// Adds or replaces a message.
    pub fn insert(&mut self, key: impl Into<String>, template: impl Into<String>) {
        self.messages.insert(key.into(), template.into());
    }

    /// The raw template for `key`.
    #[must_use]
    pub fn get_raw(&self, key: &str) -> Option<&str> {
        self.messages.get(key).map(String::as_str)
    }

    /// The rendered template for `key`; a missing key renders as the key itself so the
    /// problem is visible in game.
    #[must_use]
    pub fn render(&self, key: &str, vars: &[(&str, &str)]) -> String {
        self.get_raw(key)
            .map_or_else(|| key.to_string(), |t| render(t, vars))
    }

    /// The coloured component for `key`.
    #[must_use]
    pub fn component(&self, key: &str, vars: &[(&str, &str)]) -> TextComponent {
        colorize(&self.render(key, vars))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_codes() {
        assert_eq!(
            translate_color_codes("&aHi &lthere", '&'),
            "\u{a7}aHi \u{a7}lthere"
        );
        assert_eq!(translate_color_codes("a & b &z", '&'), "a & b &z");
        assert_eq!(translate_color_codes("&Ab", '&'), "\u{a7}ab");
    }

    #[test]
    fn translates_hex() {
        assert_eq!(
            translate_color_codes("&#FF00aaX", '&'),
            "\u{a7}x\u{a7}f\u{a7}f\u{a7}0\u{a7}0\u{a7}a\u{a7}aX"
        );
        assert_eq!(translate_color_codes("&#12", '&'), "&#12");
    }

    #[test]
    fn strips_codes() {
        assert_eq!(
            strip_color_codes("\u{a7}aHi\u{a7}x\u{a7}f\u{a7}f\u{a7}0\u{a7}0\u{a7}a\u{a7}a!"),
            "Hi!"
        );
    }

    #[test]
    fn renders_placeholders() {
        assert_eq!(
            render("Hi {name}, {n} left", &[("name", "Bob"), ("n", "3")]),
            "Hi Bob, 3 left"
        );
        assert_eq!(
            render("{unknown} {name", &[("name", "x")]),
            "{unknown} {name"
        );
        assert_eq!(render("{a}", &[("a", "{b}"), ("b", "no")]), "{b}");
    }

    #[test]
    fn catalog_from_config() {
        let config = PluginConfig::from_toml_str(
            "[messages]\nwelcome = \"Hello {player}\"\n[messages.errors]\ndenied = \"No\"\n",
        )
        .unwrap();
        let catalog = MessageCatalog::from_config(&config, "messages");
        assert_eq!(catalog.render("welcome", &[("player", "Al")]), "Hello Al");
        assert_eq!(catalog.get_raw("errors.denied"), Some("No"));
        assert_eq!(catalog.render("nope", &[]), "nope");
    }
}
