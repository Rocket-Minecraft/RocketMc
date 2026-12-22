//! A small file-backed money system (Vault-style balances) stored in the
//! plugin's data folder as TOML.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::economy::{Economy, account_of};
//!
//! let eco = Economy::load(&ctx)?;               // reads/creates economy.toml
//! let id = account_of(&player);
//! eco.deposit(&id, 50.0)?;
//! eco.withdraw(&id, 20.0)?;                    // Err(InsufficientFunds) if too poor
//! player.send_message(&format!("&aBalance: {}", eco.format(eco.balance(&id))));
//! ```
//!
//! Amounts are stored as whole cents (no floating point drift). Requires the
//! `fs.read.data` and `fs.write.data` permissions. Every change is saved
//! immediately. This is per-plugin storage; other plugins cannot read it.

use crate::{
    Context, Player,
    config::{ConfigError, PluginConfig},
};
use std::{fmt, path::Path, sync::Mutex};

const DEFAULTS: &str = "currency = \"$\"\nstarting_balance = 0\n\n[balances]\n";

/// Why an economy operation failed.
#[derive(Debug, Clone, PartialEq)]
pub enum EconomyError {
    /// The amount was negative, zero where not allowed, or not finite.
    InvalidAmount,
    /// The account does not have enough money.
    InsufficientFunds {
        /// Current balance.
        balance: f64,
        /// Amount that was required.
        needed: f64,
    },
    /// The balance file could not be written.
    Storage(String),
}

impl fmt::Display for EconomyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidAmount => write!(f, "invalid amount"),
            Self::InsufficientFunds { balance, needed } => {
                write!(f, "insufficient funds ({balance:.2} < {needed:.2})")
            }
            Self::Storage(e) => write!(f, "could not save balances: {e}"),
        }
    }
}

impl std::error::Error for EconomyError {}

/// Stable account id for a player (their UUID as 32 hex digits).
#[must_use]
pub fn account_of(player: &Player) -> String {
    let id = player.get_id();
    format!("{:016x}{:016x}", id.high, id.low)
}

fn to_cents(amount: f64) -> Option<i64> {
    if !amount.is_finite() || amount < 0.0 || amount > 9.0e13 {
        return None;
    }
    Some((amount * 100.0).round() as i64)
}

fn from_cents(cents: i64) -> f64 {
    cents as f64 / 100.0
}

/// File-backed balances keyed by account id.
pub struct Economy {
    config: Mutex<PluginConfig>,
}

impl Economy {
    /// Loads (or creates) `economy.toml` in the plugin data folder.
    ///
    /// # Errors
    /// Returns an error if the file cannot be read, written or parsed.
    pub fn load(context: &Context) -> Result<Self, ConfigError> {
        Self::open(context.get_data_folder())
    }

    /// Same as [`load`](Self::load) with an explicit folder.
    ///
    /// # Errors
    /// See [`load`](Self::load).
    pub fn open(folder: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Ok(Self {
            config: Mutex::new(PluginConfig::open(folder, "economy.toml", DEFAULTS)?),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, PluginConfig> {
        self.config.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn path(account: &str) -> String {
        format!("balances.{account}")
    }

    fn read_cents(config: &PluginConfig, account: &str) -> i64 {
        config
            .get_i64(&Self::path(account))
            .unwrap_or_else(|| config.get_i64_or("starting_balance", 0) * 100)
    }

    fn write_cents(
        config: &mut PluginConfig,
        account: &str,
        cents: i64,
    ) -> Result<(), EconomyError> {
        config.set(&Self::path(account), cents);
        config
            .save()
            .map_err(|e| EconomyError::Storage(e.to_string()))
    }

    /// Currency symbol from the config (default `$`).
    #[must_use]
    pub fn currency(&self) -> String {
        self.lock().get_string_or("currency", "$")
    }

    /// Formats an amount like `$12.50`.
    #[must_use]
    pub fn format(&self, amount: f64) -> String {
        format!("{}{:.2}", self.currency(), amount)
    }

    /// Current balance (the configured starting balance for unknown accounts).
    #[must_use]
    pub fn balance(&self, account: &str) -> f64 {
        from_cents(Self::read_cents(&self.lock(), account))
    }

    /// Returns `true` if the account has at least `amount`.
    #[must_use]
    pub fn has(&self, account: &str, amount: f64) -> bool {
        to_cents(amount).is_some_and(|c| Self::read_cents(&self.lock(), account) >= c)
    }

    /// Sets the balance exactly.
    ///
    /// # Errors
    /// [`EconomyError::InvalidAmount`] for negative/non-finite amounts, or a storage error.
    pub fn set(&self, account: &str, amount: f64) -> Result<f64, EconomyError> {
        let cents = to_cents(amount).ok_or(EconomyError::InvalidAmount)?;
        Self::write_cents(&mut self.lock(), account, cents)?;
        Ok(from_cents(cents))
    }

    /// Adds money and returns the new balance.
    ///
    /// # Errors
    /// [`EconomyError::InvalidAmount`] unless `amount > 0`, or a storage error.
    pub fn deposit(&self, account: &str, amount: f64) -> Result<f64, EconomyError> {
        let add = to_cents(amount)
            .filter(|c| *c > 0)
            .ok_or(EconomyError::InvalidAmount)?;
        let mut config = self.lock();
        let new = Self::read_cents(&config, account).saturating_add(add);
        Self::write_cents(&mut config, account, new)?;
        Ok(from_cents(new))
    }

    /// Removes money and returns the new balance.
    ///
    /// # Errors
    /// [`EconomyError::InsufficientFunds`] if the account is too poor,
    /// [`EconomyError::InvalidAmount`] unless `amount > 0`, or a storage error.
    pub fn withdraw(&self, account: &str, amount: f64) -> Result<f64, EconomyError> {
        let take = to_cents(amount)
            .filter(|c| *c > 0)
            .ok_or(EconomyError::InvalidAmount)?;
        let mut config = self.lock();
        let current = Self::read_cents(&config, account);
        if current < take {
            return Err(EconomyError::InsufficientFunds {
                balance: from_cents(current),
                needed: from_cents(take),
            });
        }
        Self::write_cents(&mut config, account, current - take)?;
        Ok(from_cents(current - take))
    }

    /// Moves money between accounts atomically (both change or neither).
    ///
    /// # Errors
    /// Same as [`withdraw`](Self::withdraw).
    pub fn transfer(&self, from: &str, to: &str, amount: f64) -> Result<(), EconomyError> {
        let cents = to_cents(amount)
            .filter(|c| *c > 0)
            .ok_or(EconomyError::InvalidAmount)?;
        let mut config = self.lock();
        let from_balance = Self::read_cents(&config, from);
        if from_balance < cents {
            return Err(EconomyError::InsufficientFunds {
                balance: from_cents(from_balance),
                needed: from_cents(cents),
            });
        }
        let to_balance = Self::read_cents(&config, to);
        Self::write_cents(&mut config, from, from_balance - cents)?;
        if let Err(e) = Self::write_cents(&mut config, to, to_balance.saturating_add(cents)) {
            // Roll the first write back so no money disappears.
            let _ = Self::write_cents(&mut config, from, from_balance);
            return Err(e);
        }
        Ok(())
    }

    /// The `limit` richest accounts, highest first, as `(account, balance)`.
    #[must_use]
    pub fn top(&self, limit: usize) -> Vec<(String, f64)> {
        let config = self.lock();
        let mut all: Vec<(String, i64)> = config
            .keys("balances")
            .into_iter()
            .filter_map(|k| config.get_i64(&Self::path(&k)).map(|c| (k, c)))
            .collect();
        all.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        all.into_iter()
            .take(limit)
            .map(|(k, c)| (k, from_cents(c)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_economy(name: &str) -> (Economy, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("rocketmc-eco-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Economy::open(&dir).expect("open"), dir)
    }

    #[test]
    fn deposit_withdraw_and_persist() {
        let (eco, dir) = temp_economy("basic");
        assert_eq!(eco.balance("a"), 0.0);
        assert_eq!(eco.deposit("a", 10.25).unwrap(), 10.25);
        assert_eq!(eco.withdraw("a", 0.25).unwrap(), 10.0);
        assert!(matches!(
            eco.withdraw("a", 99.0),
            Err(EconomyError::InsufficientFunds { .. })
        ));
        assert_eq!(eco.deposit("a", -1.0), Err(EconomyError::InvalidAmount));
        assert_eq!(eco.deposit("a", f64::NAN), Err(EconomyError::InvalidAmount));
        // reload from disk
        let again = Economy::open(&dir).unwrap();
        assert_eq!(again.balance("a"), 10.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn transfer_and_top() {
        let (eco, dir) = temp_economy("transfer");
        eco.deposit("a", 100.0).unwrap();
        eco.transfer("a", "b", 30.5).unwrap();
        assert_eq!(eco.balance("a"), 69.5);
        assert_eq!(eco.balance("b"), 30.5);
        assert!(eco.transfer("b", "a", 1000.0).is_err());
        assert_eq!(eco.balance("b"), 30.5);
        let top = eco.top(1);
        assert_eq!(top, vec![("a".to_string(), 69.5)]);
        assert_eq!(eco.format(1.5), "$1.50");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn no_float_drift() {
        let (eco, dir) = temp_economy("drift");
        for _ in 0..10 {
            eco.deposit("a", 0.1).unwrap();
        }
        assert_eq!(eco.balance("a"), 1.0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
