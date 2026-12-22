//! Saved locations: server-wide warps and per-player homes (with a home limit).
//!
//! ```rust,ignore
//! let warps = Warps::open(ctx.get_data_folder())?;
//! warps.set("spawn", &Location::new("world", 0.5, 64.0, 0.5))?;
//! let homes = Homes::open(ctx.get_data_folder())?;
//! homes.set(&account_of(&p), "base", &loc, 3)?;
//! ```

use crate::{
    config::{ConfigError, PluginConfig},
    location::Location,
};
use std::{fmt, path::Path, sync::Mutex};

fn key(name: &str) -> String {
    name.trim().to_lowercase().replace('.', "_")
}

fn lock(m: &Mutex<PluginConfig>) -> std::sync::MutexGuard<'_, PluginConfig> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Named, server-wide locations (`/warp`, `/setwarp`), stored in `warps.toml`.
pub struct Warps {
    config: Mutex<PluginConfig>,
}

impl Warps {
    /// Opens (or creates) `warps.toml` in `folder`.
    ///
    /// # Errors
    /// Fails if the file cannot be read, written or parsed.
    pub fn open(folder: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Ok(Self {
            config: Mutex::new(PluginConfig::open(folder, "warps.toml", "[warps]\n")?),
        })
    }

    /// Creates or moves a warp.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn set(&self, name: &str, location: &Location) -> Result<(), ConfigError> {
        let mut c = lock(&self.config);
        c.set(&format!("warps.{}", key(name)), location.to_string());
        c.save()
    }

    /// Looks up a warp.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<Location> {
        lock(&self.config)
            .get_str(&format!("warps.{}", key(name)))?
            .parse()
            .ok()
    }

    /// Deletes a warp; returns whether it existed.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn remove(&self, name: &str) -> Result<bool, ConfigError> {
        let mut c = lock(&self.config);
        let had = c.remove(&format!("warps.{}", key(name))).is_some();
        if had {
            c.save()?;
        }
        Ok(had)
    }

    /// All warp names, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        lock(&self.config).keys("warps")
    }
}

/// Why a home could not be saved.
#[derive(Debug)]
pub enum HomeError {
    /// The player already has `limit` homes.
    LimitReached(usize),
    /// Saving failed.
    Storage(ConfigError),
}

impl fmt::Display for HomeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitReached(n) => write!(f, "home limit reached ({n})"),
            Self::Storage(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for HomeError {}

/// Per-player homes stored in `homes.toml`, keyed by account id.
pub struct Homes {
    config: Mutex<PluginConfig>,
}

impl Homes {
    /// Opens (or creates) `homes.toml` in `folder`.
    ///
    /// # Errors
    /// Fails if the file cannot be read, written or parsed.
    pub fn open(folder: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Ok(Self {
            config: Mutex::new(PluginConfig::open(folder, "homes.toml", "[homes]\n")?),
        })
    }

    /// Saves a home. Overwriting an existing home never counts against `limit`.
    ///
    /// # Errors
    /// [`HomeError::LimitReached`] when a new home would exceed `limit`.
    pub fn set(
        &self,
        id: &str,
        name: &str,
        location: &Location,
        limit: usize,
    ) -> Result<(), HomeError> {
        let mut c = lock(&self.config);
        let base = format!("homes.{}", key(id));
        let path = format!("{base}.{}", key(name));
        if !c.contains(&path) && c.keys(&base).len() >= limit {
            return Err(HomeError::LimitReached(limit));
        }
        c.set(&path, location.to_string());
        c.save().map_err(HomeError::Storage)
    }

    /// Looks up a home.
    #[must_use]
    pub fn get(&self, id: &str, name: &str) -> Option<Location> {
        lock(&self.config)
            .get_str(&format!("homes.{}.{}", key(id), key(name)))?
            .parse()
            .ok()
    }

    /// Deletes a home; returns whether it existed.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn remove(&self, id: &str, name: &str) -> Result<bool, ConfigError> {
        let mut c = lock(&self.config);
        let had = c
            .remove(&format!("homes.{}.{}", key(id), key(name)))
            .is_some();
        if had {
            c.save()?;
        }
        Ok(had)
    }

    /// Names of a player's homes.
    #[must_use]
    pub fn names(&self, id: &str) -> Vec<String> {
        lock(&self.config).keys(&format!("homes.{}", key(id)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warps_and_homes_round_trip_with_limit() {
        let dir = std::env::temp_dir().join(format!("rmc-loc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loc = Location::new("world", 1.5, 64.0, -3.0).with_rotation(90.0, 10.0);
        let warps = Warps::open(&dir).unwrap();
        warps.set("Spawn", &loc).unwrap();
        assert_eq!(Warps::open(&dir).unwrap().get("spawn"), Some(loc.clone()));
        assert_eq!(warps.names(), vec!["spawn".to_string()]);
        assert!(warps.remove("SPAWN").unwrap());
        assert!(warps.get("spawn").is_none());

        let homes = Homes::open(&dir).unwrap();
        homes.set("p1", "a", &loc, 2).unwrap();
        homes.set("p1", "b", &loc, 2).unwrap();
        homes.set("p1", "a", &loc, 2).unwrap();
        assert!(matches!(
            homes.set("p1", "c", &loc, 2),
            Err(HomeError::LimitReached(2))
        ));
        homes.set("p2", "a", &loc, 2).unwrap();
        assert_eq!(homes.names("p1").len(), 2);
        assert!(homes.remove("p1", "a").unwrap());
        homes.set("p1", "c", &loc, 2).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
