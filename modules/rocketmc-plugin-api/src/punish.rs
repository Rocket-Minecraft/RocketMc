//! Mutes / bans / jails with optional expiry, persisted to `<name>.toml`.
//!
//! ```rust,ignore
//! let mutes = PunishmentList::open(ctx.get_data_folder(), "mutes")?;
//! mutes.punish(&account_of(&p), "spam", "Console", Some(Duration::from_secs(600)))?;
//! if let Some(m) = mutes.active(&account_of(&p)) { p.send_message(&format!("&cMuted: {}", m.reason)); }
//! ```

use crate::config::{ConfigError, PluginConfig};
use std::{
    path::Path,
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// An active punishment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Punishment {
    /// Why it was issued.
    pub reason: String,
    /// Who issued it.
    pub by: String,
    /// Unix seconds when it was issued.
    pub issued: u64,
    /// Unix seconds when it ends; `None` means permanent.
    pub until: Option<u64>,
}

impl Punishment {
    /// Time left, or `None` if permanent.
    #[must_use]
    pub fn remaining(&self) -> Option<Duration> {
        self.until
            .map(|u| Duration::from_secs(u.saturating_sub(now_secs())))
    }
}

/// Current Unix time in seconds.
#[must_use]
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A file-backed list of punishments keyed by account id.
pub struct PunishmentList {
    config: Mutex<PluginConfig>,
}

impl PunishmentList {
    /// Opens `<file_stem>.toml` inside `folder`.
    ///
    /// # Errors
    /// Fails if the file cannot be read, written or parsed.
    pub fn open(folder: impl AsRef<Path>, file_stem: &str) -> Result<Self, ConfigError> {
        let config = PluginConfig::open(folder, &format!("{file_stem}.toml"), "[entries]\n")?;
        Ok(Self {
            config: Mutex::new(config),
        })
    }

    fn with<R>(&self, f: impl FnOnce(&mut PluginConfig) -> R) -> R {
        f(&mut self.config.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Issues a punishment; `duration` of `None` is permanent.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn punish(
        &self,
        id: &str,
        reason: &str,
        by: &str,
        duration: Option<Duration>,
    ) -> Result<(), ConfigError> {
        let now = now_secs();
        self.with(|c| {
            let base = format!("entries.{id}");
            c.set(&format!("{base}.reason"), reason.to_string());
            c.set(&format!("{base}.by"), by.to_string());
            c.set(&format!("{base}.issued"), now as i64);
            match duration {
                Some(d) => c.set(
                    &format!("{base}.until"),
                    now.saturating_add(d.as_secs()) as i64,
                ),
                None => {
                    c.remove(&format!("{base}.until"));
                }
            }
            c.save()
        })
    }

    /// Ends a punishment early; returns whether there was one.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn pardon(&self, id: &str) -> Result<bool, ConfigError> {
        self.with(|c| {
            let had = c.remove(&format!("entries.{id}")).is_some();
            if had {
                c.save()?;
            }
            Ok(had)
        })
    }

    /// The punishment if it is still in force. Expired entries are cleaned up.
    #[must_use]
    pub fn active(&self, id: &str) -> Option<Punishment> {
        let found = self.with(|c| {
            let base = format!("entries.{id}");
            c.contains(&base).then(|| Punishment {
                reason: c.get_string_or(&format!("{base}.reason"), ""),
                by: c.get_string_or(&format!("{base}.by"), ""),
                issued: c.get_i64_or(&format!("{base}.issued"), 0).max(0) as u64,
                until: c.get_i64(&format!("{base}.until")).map(|u| u.max(0) as u64),
            })
        })?;
        if found.until.is_some_and(|u| u <= now_secs()) {
            let _ = self.pardon(id);
            return None;
        }
        Some(found)
    }

    /// Ids with an entry (may include expired ones not yet cleaned).
    #[must_use]
    pub fn ids(&self) -> Vec<String> {
        self.with(|c| c.keys("entries"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permanent_timed_and_pardon() {
        let dir = std::env::temp_dir().join(format!("rmc-pun-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let list = PunishmentList::open(&dir, "mutes").unwrap();
        list.punish("a", "spam", "con", None).unwrap();
        list.punish("b", "x", "con", Some(Duration::from_secs(3600)))
            .unwrap();
        assert!(list.active("a").unwrap().remaining().is_none());
        assert!(list.active("b").unwrap().remaining().unwrap().as_secs() > 3500);
        assert!(list.pardon("a").unwrap());
        assert!(list.active("a").is_none());
        list.punish("c", "old", "con", Some(Duration::ZERO))
            .unwrap();
        assert!(list.active("c").is_none());
        assert!(!list.ids().contains(&"c".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
