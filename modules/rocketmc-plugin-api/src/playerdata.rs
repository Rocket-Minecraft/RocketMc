//! Per-player key/value storage persisted in the plugin data folder (TOML).
//!
//! ```rust,ignore
//! let data = PlayerData::load(&ctx)?;
//! let id = account_of(&player);
//! data.add_i64(&id, "kills", 1);
//! let kills = data.get_i64(&id, "kills").unwrap_or(0);
//! ```
//!
//! Requires `fs.read.data` and `fs.write.data`. Every write is saved immediately.

use crate::{
    Context,
    config::{ConfigError, PluginConfig},
};
use std::{path::Path, sync::Mutex};

/// File-backed per-player values, addressed by account id (see
/// [`account_of`](crate::economy::account_of)) and key.
pub struct PlayerData {
    config: Mutex<PluginConfig>,
}

fn path(id: &str, key: &str) -> String {
    let clean = |s: &str| s.replace('.', "_");
    format!("players.{}.{}", clean(id), clean(key))
}

impl PlayerData {
    /// Loads (or creates) `playerdata.toml` in the plugin data folder.
    ///
    /// # Errors
    /// Fails if the file cannot be read, written or parsed.
    pub fn load(context: &Context) -> Result<Self, ConfigError> {
        Self::open(context.get_data_folder())
    }

    /// Same as [`load`](Self::load) with an explicit folder.
    ///
    /// # Errors
    /// Fails if the file cannot be read, written or parsed.
    pub fn open(folder: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Ok(Self {
            config: Mutex::new(PluginConfig::open(
                folder,
                "playerdata.toml",
                "[players]\n",
            )?),
        })
    }

    fn with<R>(&self, f: impl FnOnce(&mut PluginConfig) -> R) -> R {
        f(&mut self.config.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn put(&self, id: &str, key: &str, value: impl Into<toml::Value>) -> Result<(), ConfigError> {
        self.with(|c| {
            c.set(&path(id, key), value);
            c.save()
        })
    }

    /// Integer value.
    #[must_use]
    pub fn get_i64(&self, id: &str, key: &str) -> Option<i64> {
        self.with(|c| c.get_i64(&path(id, key)))
    }

    /// String value.
    #[must_use]
    pub fn get_str(&self, id: &str, key: &str) -> Option<String> {
        self.with(|c| c.get_str(&path(id, key)).map(str::to_string))
    }

    /// Boolean value.
    #[must_use]
    pub fn get_bool(&self, id: &str, key: &str) -> Option<bool> {
        self.with(|c| c.get_bool(&path(id, key)))
    }

    /// Stores an integer.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn set_i64(&self, id: &str, key: &str, value: i64) -> Result<(), ConfigError> {
        self.put(id, key, value)
    }

    /// Stores a string.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn set_str(&self, id: &str, key: &str, value: &str) -> Result<(), ConfigError> {
        self.put(id, key, value.to_string())
    }

    /// Stores a boolean.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn set_bool(&self, id: &str, key: &str, value: bool) -> Result<(), ConfigError> {
        self.put(id, key, value)
    }

    /// Adds `delta` to an integer (starting from 0) and returns the new value.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn add_i64(&self, id: &str, key: &str, delta: i64) -> Result<i64, ConfigError> {
        let next = self.get_i64(id, key).unwrap_or(0).saturating_add(delta);
        self.put(id, key, next)?;
        Ok(next)
    }

    /// Removes one value.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn remove(&self, id: &str, key: &str) -> Result<(), ConfigError> {
        self.with(|c| {
            c.remove(&path(id, key));
            c.save()
        })
    }

    /// All account ids that have stored data.
    #[must_use]
    pub fn players(&self) -> Vec<String> {
        self.with(|c| c.keys("players"))
    }

    /// Reads the integer `key` of every player, for building leaderboards.
    #[must_use]
    pub fn all_i64(&self, key: &str) -> Vec<(String, i64)> {
        self.players()
            .into_iter()
            .filter_map(|id| self.get_i64(&id, key).map(|v| (id, v)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_values_and_survives_reload() {
        let dir = std::env::temp_dir().join(format!("rmc-pd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let pd = PlayerData::open(&dir).unwrap();
        assert_eq!(pd.add_i64("abc", "kills", 2).unwrap(), 2);
        assert_eq!(pd.add_i64("abc", "kills", 3).unwrap(), 5);
        pd.set_str("abc", "title.x", "King").unwrap();
        pd.set_bool("abc", "fly", true).unwrap();
        let again = PlayerData::open(&dir).unwrap();
        assert_eq!(again.get_i64("abc", "kills"), Some(5));
        assert_eq!(again.get_str("abc", "title.x").as_deref(), Some("King"));
        assert_eq!(again.get_bool("abc", "fly"), Some(true));
        assert_eq!(again.all_i64("kills"), vec![("abc".to_string(), 5)]);
        again.remove("abc", "kills").unwrap();
        assert_eq!(again.get_i64("abc", "kills"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
