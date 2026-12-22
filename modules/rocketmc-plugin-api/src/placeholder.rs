//! PlaceholderAPI-style `{name}` / `%name%` expansion with lazily evaluated values.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::{Player, placeholder::Placeholders};
//!
//! let mut ph: Placeholders<Player> = Placeholders::new();
//! ph.register("name", |p| p.get_name());
//! ph.register("health", |p| format!("{:.0}", p.get_health()));
//! let line = ph.apply("&aHi {name}, you have %health% hp", &player);
//! ```

use std::collections::HashMap;

type Resolver<C> = Box<dyn Fn(&C) -> String + Send + Sync>;

/// A registry of named placeholders evaluated against a context value `C`
/// (usually a [`Player`](crate::Player)).
pub struct Placeholders<C: ?Sized> {
    resolvers: HashMap<String, Resolver<C>>,
}

impl<C: ?Sized> Default for Placeholders<C> {
    fn default() -> Self {
        Self::new()
    }
}

impl<C: ?Sized> Placeholders<C> {
    /// Creates an empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            resolvers: HashMap::new(),
        }
    }

    /// Registers (or replaces) a placeholder. Names are case-insensitive.
    pub fn register<F>(&mut self, name: &str, resolver: F) -> &mut Self
    where
        F: Fn(&C) -> String + Send + Sync + 'static,
    {
        self.resolvers
            .insert(name.to_lowercase(), Box::new(resolver));
        self
    }

    /// Registers a placeholder that always expands to the same text.
    pub fn register_static(&mut self, name: &str, value: impl Into<String>) -> &mut Self {
        let value: String = value.into();
        self.register(name, move |_| value.clone())
    }

    /// Whether a placeholder with this name exists.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.resolvers.contains_key(&name.to_lowercase())
    }

    /// Evaluates a single placeholder by name.
    #[must_use]
    pub fn resolve(&self, name: &str, context: &C) -> Option<String> {
        self.resolvers.get(&name.to_lowercase()).map(|f| f(context))
    }

    /// Replaces every known `{name}` and `%name%` in `text`; unknown ones are left as is.
    #[must_use]
    pub fn apply(&self, text: &str, context: &C) -> String {
        let mut out = String::with_capacity(text.len());
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let open = chars[i];
            let close = match open {
                '{' => Some('}'),
                '%' => Some('%'),
                _ => None,
            };
            if let Some(close) = close {
                if let Some(len) = chars[i + 1..].iter().position(|c| *c == close) {
                    let name: String = chars[i + 1..i + 1 + len].iter().collect();
                    if !name.is_empty() && !name.contains(char::is_whitespace) {
                        if let Some(value) = self.resolve(&name, context) {
                            out.push_str(&value);
                            i += len + 2;
                            continue;
                        }
                    }
                }
            }
            out.push(open);
            i += 1;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_both_styles_and_keeps_unknown() {
        let mut ph: Placeholders<i32> = Placeholders::new();
        ph.register("n", |n| n.to_string());
        ph.register_static("srv", "RocketMC");
        assert_eq!(
            ph.apply("a {n} b %N% {nope} 100% {srv}", &7),
            "a 7 b 7 {nope} 100% RocketMC"
        );
    }
}
