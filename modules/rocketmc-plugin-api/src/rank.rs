//! Ranks / permission groups with prefixes, weights, inheritance and wildcards
//! (a tiny LuckPerms), persisted in `ranks.toml`.
//!
//! ```rust,ignore
//! let mut ranks = Ranks::open(ctx.get_data_folder())?;
//! ranks.define("mod", "&9[Mod] ", 50, &["kick.use", "mute.*"], None)?;
//! ranks.set_player_rank(&account_of(&p), "mod")?;
//! if ranks.has_permission(&account_of(&p), "mute.use") { /* ... */ }
//! ```

use crate::config::{ConfigError, PluginConfig};
use std::{collections::BTreeSet, path::Path};

/// A rank definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rank {
    /// Rank name (lower case).
    pub name: String,
    /// Chat/tab prefix (`&` codes).
    pub prefix: String,
    /// Higher weight = more important (decides which prefix to show).
    pub weight: i32,
    /// Permission nodes; `*` and `prefix.*` wildcards and `-node` negations allowed.
    pub permissions: Vec<String>,
    /// Name of the rank whose permissions are also granted.
    pub inherits: Option<String>,
}

/// File-backed rank set and player assignments.
pub struct Ranks {
    config: PluginConfig,
}

/// Whether `granted` (possibly a wildcard) covers `node`.
#[must_use]
pub fn node_matches(granted: &str, node: &str) -> bool {
    let (granted, node) = (granted.to_lowercase(), node.to_lowercase());
    if granted == "*" || granted == node {
        return true;
    }
    granted
        .strip_suffix(".*")
        .is_some_and(|base| node == base || node.starts_with(&format!("{base}.")))
}

impl Ranks {
    /// Opens (or creates) `ranks.toml` in `folder`.
    ///
    /// # Errors
    /// Fails if the file cannot be read, written or parsed.
    pub fn open(folder: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Ok(Self {
            config: PluginConfig::open(folder, "ranks.toml", "[ranks]\n[players]\n")?,
        })
    }

    /// Creates or replaces a rank.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn define(
        &mut self,
        name: &str,
        prefix: &str,
        weight: i32,
        permissions: &[&str],
        inherits: Option<&str>,
    ) -> Result<(), ConfigError> {
        let base = format!("ranks.{}", name.to_lowercase());
        self.config.remove(&base);
        self.config
            .set(&format!("{base}.prefix"), prefix.to_string());
        self.config
            .set(&format!("{base}.weight"), i64::from(weight));
        let list: Vec<toml::Value> = permissions
            .iter()
            .map(|p| toml::Value::String((*p).to_string()))
            .collect();
        self.config
            .set(&format!("{base}.permissions"), toml::Value::Array(list));
        if let Some(parent) = inherits {
            self.config
                .set(&format!("{base}.inherits"), parent.to_lowercase());
        }
        self.config.save()
    }

    /// Looks up a rank.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<Rank> {
        let name = name.to_lowercase();
        let base = format!("ranks.{name}");
        self.config.contains(&base).then(|| Rank {
            prefix: self.config.get_string_or(&format!("{base}.prefix"), ""),
            weight: self.config.get_i64_or(&format!("{base}.weight"), 0) as i32,
            permissions: self
                .config
                .get_string_list(&format!("{base}.permissions"))
                .unwrap_or_default(),
            inherits: self
                .config
                .get_str(&format!("{base}.inherits"))
                .map(str::to_string),
            name,
        })
    }

    /// All rank names.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.config.keys("ranks")
    }

    /// Assigns a player to an existing rank; returns `Ok(false)` for an unknown rank.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn set_player_rank(&mut self, id: &str, rank: &str) -> Result<bool, ConfigError> {
        if self.get(rank).is_none() {
            return Ok(false);
        }
        self.config
            .set(&format!("players.{id}"), rank.to_lowercase());
        self.config.save()?;
        Ok(true)
    }

    /// Removes a player's rank assignment.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn clear_player_rank(&mut self, id: &str) -> Result<(), ConfigError> {
        self.config.remove(&format!("players.{id}"));
        self.config.save()
    }

    /// The player's rank, if assigned and still defined.
    #[must_use]
    pub fn rank_of(&self, id: &str) -> Option<Rank> {
        self.get(self.config.get_str(&format!("players.{id}"))?)
    }

    /// The player's prefix (empty if none).
    #[must_use]
    pub fn prefix_of(&self, id: &str) -> String {
        self.rank_of(id).map(|r| r.prefix).unwrap_or_default()
    }

    /// Permissions of a rank including everything inherited (cycles are ignored).
    #[must_use]
    pub fn effective_permissions(&self, rank: &str) -> Vec<String> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        let mut current = Some(rank.to_lowercase());
        while let Some(name) = current {
            if !seen.insert(name.clone()) {
                break;
            }
            let Some(r) = self.get(&name) else { break };
            // Child entries come first so they win over inherited ones.
            out.extend(r.permissions);
            current = r.inherits;
        }
        out
    }

    /// Whether the player's rank grants `node`. `-node` entries deny and win over grants
    /// at the same or a later (inherited) position.
    #[must_use]
    pub fn has_permission(&self, id: &str, node: &str) -> bool {
        let Some(rank) = self.rank_of(id) else {
            return false;
        };
        for entry in self.effective_permissions(&rank.name) {
            if let Some(denied) = entry.strip_prefix('-') {
                if node_matches(denied, node) {
                    return false;
                }
            } else if node_matches(&entry, node) {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matching() {
        assert!(node_matches("*", "a.b"));
        assert!(node_matches("mute.*", "mute.use"));
        assert!(node_matches("mute.*", "mute"));
        assert!(!node_matches("mute.*", "muted.use"));
        assert!(node_matches("A.B", "a.b"));
    }

    #[test]
    fn inheritance_prefix_and_negation() {
        let dir = std::env::temp_dir().join(format!("rmc-rank-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut r = Ranks::open(&dir).unwrap();
        r.define("member", "&7", 1, &["chat.use", "home.set"], None)
            .unwrap();
        r.define(
            "mod",
            "&9[Mod] ",
            50,
            &["-home.set", "mute.*"],
            Some("member"),
        )
        .unwrap();
        r.define("loop", "", 0, &[], Some("loop")).unwrap();
        assert!(!r.set_player_rank("p1", "nope").unwrap());
        assert!(r.set_player_rank("p1", "MOD").unwrap());
        assert!(r.has_permission("p1", "mute.use"));
        assert!(r.has_permission("p1", "chat.use"));
        assert!(!r.has_permission("p1", "home.set"));
        assert!(!r.has_permission("ghost", "chat.use"));
        assert_eq!(r.prefix_of("p1"), "&9[Mod] ");
        assert_eq!(r.effective_permissions("loop").len(), 0);
        let reopened = Ranks::open(&dir).unwrap();
        assert_eq!(reopened.rank_of("p1").unwrap().weight, 50);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
