//! Extension helpers for the generated [`Server`] resource handle.
//!
//! These helpers sit on top of the WIT `server` resource and remove small
//! amounts of boilerplate that plugins would otherwise repeat.

use crate::wit::rocketmc::plugin::server::{Difficulty, Server};

impl Difficulty {
    /// Returns the lowercase vanilla name of this difficulty
    /// (`"peaceful"`, `"easy"`, `"normal"` or `"hard"`).
    pub const fn name(self) -> &'static str {
        match self {
            Difficulty::Peaceful => "peaceful",
            Difficulty::Easy => "easy",
            Difficulty::Normal => "normal",
            Difficulty::Hard => "hard",
        }
    }
}

/// Error returned by [`ServerExt::set_difficulty_by_name`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownDifficulty(pub String);

impl std::fmt::Display for UnknownDifficulty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "unknown difficulty: {} (use peaceful|easy|normal|hard)",
            self.0
        )
    }
}

impl std::error::Error for UnknownDifficulty {}

/// Extra conveniences for the server resource handle.
pub trait ServerExt {
    /// Sets the server difficulty by its vanilla name (case-insensitive),
    /// for example `"hard"`. This matches the behavior of the vanilla
    /// `/difficulty` command: the change is broadcast to every player.
    ///
    /// # Errors
    ///
    /// Returns [`UnknownDifficulty`] if `name` is not one of
    /// `peaceful`, `easy`, `normal` or `hard`.
    fn set_difficulty_by_name(&self, name: &str) -> Result<(), UnknownDifficulty>;

    /// Returns `true` if this server runs in hardcore mode. In hardcore mode
    /// the difficulty is always hard and cannot be changed.
    fn is_hardcore_difficulty(&self) -> bool;
}

impl ServerExt for Server {
    fn set_difficulty_by_name(&self, name: &str) -> Result<(), UnknownDifficulty> {
        match name.trim().to_ascii_lowercase().as_str() {
            "peaceful" => {
                self.set_difficulty(Difficulty::Peaceful);
                Ok(())
            }
            "easy" => {
                self.set_difficulty(Difficulty::Easy);
                Ok(())
            }
            "normal" => {
                self.set_difficulty(Difficulty::Normal);
                Ok(())
            }
            "hard" => {
                self.set_difficulty(Difficulty::Hard);
                Ok(())
            }
            _ => Err(UnknownDifficulty(name.trim().to_string())),
        }
    }

    fn is_hardcore_difficulty(&self) -> bool {
        self.is_hardcore()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difficulty_names() {
        assert_eq!(Difficulty::Peaceful.name(), "peaceful");
        assert_eq!(Difficulty::Hard.name(), "hard");
    }

    #[test]
    fn unknown_difficulty_display() {
        let err = UnknownDifficulty("ultra".to_string());
        assert_eq!(
            err.to_string(),
            "unknown difficulty: ultra (use peaceful|easy|normal|hard)"
        );
    }
}
