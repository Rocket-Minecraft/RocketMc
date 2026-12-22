//! Namespaced identifiers (`minecraft:stone`, Bukkit `NamespacedKey`).

use std::{fmt, str::FromStr};

/// Default namespace used when none is given.
pub const MINECRAFT_NAMESPACE: &str = "minecraft";

/// Why a key failed to parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// Namespace is empty or has characters outside `a-z 0-9 _ - .`.
    InvalidNamespace(String),
    /// Path is empty or has characters outside `a-z 0-9 _ - . /`.
    InvalidPath(String),
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidNamespace(s) => write!(f, "invalid namespace '{s}'"),
            Self::InvalidPath(s) => write!(f, "invalid key path '{s}'"),
        }
    }
}

impl std::error::Error for KeyError {}

fn valid_namespace(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '.'))
}

fn valid_path(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-' | '.' | '/'))
}

/// A `namespace:path` identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NamespacedKey {
    namespace: String,
    path: String,
}

impl NamespacedKey {
    /// Creates a validated key.
    ///
    /// # Errors
    /// Returns [`KeyError`] when either part contains invalid characters or is empty.
    pub fn new(namespace: impl Into<String>, path: impl Into<String>) -> Result<Self, KeyError> {
        let (namespace, path) = (namespace.into(), path.into());
        if !valid_namespace(&namespace) {
            return Err(KeyError::InvalidNamespace(namespace));
        }
        if !valid_path(&path) {
            return Err(KeyError::InvalidPath(path));
        }
        Ok(Self { namespace, path })
    }

    /// Creates a key in the `minecraft` namespace.
    ///
    /// # Errors
    /// Returns [`KeyError::InvalidPath`] for an invalid path.
    pub fn minecraft(path: impl Into<String>) -> Result<Self, KeyError> {
        Self::new(MINECRAFT_NAMESPACE, path)
    }

    /// The namespace part.
    #[must_use]
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    /// The path part.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }
}

impl fmt::Display for NamespacedKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.namespace, self.path)
    }
}

impl FromStr for NamespacedKey {
    type Err = KeyError;

    /// Parses `namespace:path`, or just `path` (namespace defaults to `minecraft`).
    fn from_str(s: &str) -> Result<Self, KeyError> {
        match s.split_once(':') {
            Some((ns, path)) => Self::new(ns, path),
            None => Self::minecraft(s),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_with_and_without_namespace() {
        let a: NamespacedKey = "stone".parse().unwrap();
        assert_eq!(a.to_string(), "minecraft:stone");
        let b: NamespacedKey = "myplugin:items/ruby".parse().unwrap();
        assert_eq!((b.namespace(), b.path()), ("myplugin", "items/ruby"));
        assert!("Bad:Key".parse::<NamespacedKey>().is_err());
    }
}
