//! Per-plugin configuration files, the RocketMC equivalent of Bukkit's
//! `getConfig()` / `saveDefaultConfig()` / `reloadConfig()`.
//!
//! Configs are TOML files stored in the plugin's private data folder and are
//! addressed with dotted paths (`"messages.welcome"`). Plugins using this module
//! need the `fs.read.data` and `fs.write.data` permissions.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::config::PluginConfig;
//!
//! const DEFAULTS: &str = r#"
//! prefix = "&6[MyPlugin]&r "
//! [limits]
//! max-homes = 3
//! "#;
//!
//! fn on_load(&self, context: Context) -> Result<(), String> {
//!     let config = PluginConfig::load(&context, "config.toml", DEFAULTS)
//!         .map_err(|e| e.to_string())?;
//!     let max_homes = config.get_i64_or("limits.max-homes", 3);
//!     Ok(())
//! }
//! ```

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};
use toml::{Table, Value};

/// Errors produced while loading or saving a [`PluginConfig`].
#[derive(Debug)]
pub enum ConfigError {
    /// The file could not be read or written.
    Io(io::Error),
    /// The file (or the built-in defaults) is not valid TOML.
    Parse(String),
    /// The in-memory config could not be written back as TOML.
    Serialize(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "config i/o error: {e}"),
            Self::Parse(e) => write!(f, "config parse error: {e}"),
            Self::Serialize(e) => write!(f, "config serialize error: {e}"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<io::Error> for ConfigError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

/// A TOML configuration file with dotted-path accessors.
#[derive(Debug, Clone)]
pub struct PluginConfig {
    path: PathBuf,
    defaults: Table,
    root: Table,
}

fn parse(text: &str) -> Result<Table, ConfigError> {
    text.parse::<Table>()
        .map_err(|e| ConfigError::Parse(e.to_string()))
}

/// Copies every key from `defaults` that is missing in `target`. Returns whether anything was added.
fn merge_missing(target: &mut Table, defaults: &Table) -> bool {
    let mut changed = false;
    for (key, default_value) in defaults {
        match target.get_mut(key) {
            None => {
                target.insert(key.clone(), default_value.clone());
                changed = true;
            }
            Some(Value::Table(existing)) => {
                if let Value::Table(default_table) = default_value {
                    changed |= merge_missing(existing, default_table);
                }
            }
            Some(_) => {}
        }
    }
    changed
}

impl PluginConfig {
    /// Loads `file_name` from the plugin's data folder (see
    /// [`Context::get_data_folder`](crate::Context::get_data_folder)).
    ///
    /// If the file does not exist it is created from `defaults`
    /// (Bukkit's `saveDefaultConfig`). Keys present in `defaults` but missing from
    /// an existing file are added and the file is saved.
    ///
    /// # Errors
    /// Returns an error if the file cannot be read/written or contains invalid TOML.
    /// An invalid existing file is never overwritten.
    pub fn load(
        context: &crate::Context,
        file_name: &str,
        defaults: &str,
    ) -> Result<Self, ConfigError> {
        Self::open(context.get_data_folder(), file_name, defaults)
    }

    /// Same as [`load`](Self::load) but with an explicit folder.
    ///
    /// # Errors
    /// See [`load`](Self::load).
    pub fn open(
        folder: impl AsRef<Path>,
        file_name: &str,
        defaults: &str,
    ) -> Result<Self, ConfigError> {
        let folder = folder.as_ref();
        fs::create_dir_all(folder)?;
        let path = folder.join(file_name);
        let default_table = parse(defaults)?;

        let mut config = if path.exists() {
            let root = parse(&fs::read_to_string(&path)?)?;
            Self {
                path,
                defaults: default_table.clone(),
                root,
            }
        } else {
            let config = Self {
                path,
                defaults: default_table.clone(),
                root: default_table.clone(),
            };
            config.save()?;
            config
        };

        if merge_missing(&mut config.root, &default_table) {
            config.save()?;
        }
        Ok(config)
    }

    /// Creates an in-memory config that is not backed by a file.
    ///
    /// # Errors
    /// Returns an error if `text` is not valid TOML.
    pub fn from_toml_str(text: &str) -> Result<Self, ConfigError> {
        Ok(Self {
            path: PathBuf::new(),
            defaults: Table::new(),
            root: parse(text)?,
        })
    }

    /// The file this config is stored in (empty for in-memory configs).
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Re-reads the file from disk (Bukkit's `reloadConfig`), re-applying defaults.
    ///
    /// # Errors
    /// If reading or parsing fails the in-memory values are left unchanged.
    pub fn reload(&mut self) -> Result<(), ConfigError> {
        let mut root = parse(&fs::read_to_string(&self.path)?)?;
        merge_missing(&mut root, &self.defaults);
        self.root = root;
        Ok(())
    }

    /// Writes the config to disk.
    ///
    /// # Errors
    /// Returns an error if serialization or the write fails.
    pub fn save(&self) -> Result<(), ConfigError> {
        let text = toml::to_string_pretty(&self.root)
            .map_err(|e| ConfigError::Serialize(e.to_string()))?;
        fs::write(&self.path, text)?;
        Ok(())
    }

    /// Looks up a value by dotted path.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&Value> {
        let mut parts = path.split('.');
        let mut current = self.root.get(parts.next()?)?;
        for part in parts {
            current = current.as_table()?.get(part)?;
        }
        Some(current)
    }

    /// Whether a value exists at `path`.
    #[must_use]
    pub fn contains(&self, path: &str) -> bool {
        self.get(path).is_some()
    }

    /// Sets the value at `path`, creating intermediate tables as needed.
    /// Call [`save`](Self::save) to persist it.
    pub fn set(&mut self, path: &str, value: impl Into<Value>) {
        let parts: Vec<&str> = path.split('.').collect();
        let Some((last, parents)) = parts.split_last() else {
            return;
        };
        let mut table = &mut self.root;
        for part in parents {
            let entry = table
                .entry((*part).to_string())
                .or_insert_with(|| Value::Table(Table::new()));
            if !entry.is_table() {
                *entry = Value::Table(Table::new());
            }
            let Some(next) = entry.as_table_mut() else {
                return;
            };
            table = next;
        }
        table.insert((*last).to_string(), value.into());
    }

    /// Removes and returns the value at `path`.
    pub fn remove(&mut self, path: &str) -> Option<Value> {
        let parts: Vec<&str> = path.split('.').collect();
        let (last, parents) = parts.split_last()?;
        let mut table = &mut self.root;
        for part in parents {
            table = table.get_mut(*part)?.as_table_mut()?;
        }
        table.remove(*last)
    }

    /// Keys of the table at `path` (`""` for the top level).
    #[must_use]
    pub fn keys(&self, path: &str) -> Vec<String> {
        let table = if path.is_empty() {
            Some(&self.root)
        } else {
            self.get(path).and_then(Value::as_table)
        };
        table
            .map(|t| t.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// String value at `path`.
    #[must_use]
    pub fn get_str(&self, path: &str) -> Option<&str> {
        self.get(path).and_then(Value::as_str)
    }

    /// String value at `path`, or `default`.
    #[must_use]
    pub fn get_string_or(&self, path: &str, default: &str) -> String {
        self.get_str(path).unwrap_or(default).to_string()
    }

    /// Integer value at `path`.
    #[must_use]
    pub fn get_i64(&self, path: &str) -> Option<i64> {
        self.get(path).and_then(Value::as_integer)
    }

    /// Integer value at `path`, or `default`.
    #[must_use]
    pub fn get_i64_or(&self, path: &str, default: i64) -> i64 {
        self.get_i64(path).unwrap_or(default)
    }

    /// Float value at `path` (integers are accepted too).
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn get_f64(&self, path: &str) -> Option<f64> {
        match self.get(path)? {
            Value::Float(f) => Some(*f),
            Value::Integer(i) => Some(*i as f64),
            _ => None,
        }
    }

    /// Float value at `path`, or `default`.
    #[must_use]
    pub fn get_f64_or(&self, path: &str, default: f64) -> f64 {
        self.get_f64(path).unwrap_or(default)
    }

    /// Boolean value at `path`.
    #[must_use]
    pub fn get_bool(&self, path: &str) -> Option<bool> {
        self.get(path).and_then(Value::as_bool)
    }

    /// Boolean value at `path`, or `default`.
    #[must_use]
    pub fn get_bool_or(&self, path: &str, default: bool) -> bool {
        self.get_bool(path).unwrap_or(default)
    }

    /// List of strings at `path`; non-string entries are skipped.
    #[must_use]
    pub fn get_string_list(&self, path: &str) -> Option<Vec<String>> {
        let array = self.get(path)?.as_array()?;
        Some(
            array
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rocketmc-config-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    const DEFAULTS: &str = "prefix = \"hi\"\n[limits]\nmax = 3\nratio = 2\n";

    #[test]
    fn creates_file_from_defaults() {
        let dir = temp_dir();
        let config = PluginConfig::open(&dir, "config.toml", DEFAULTS).unwrap();
        assert!(dir.join("config.toml").exists());
        assert_eq!(config.get_str("prefix"), Some("hi"));
        assert_eq!(config.get_i64("limits.max"), Some(3));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn dotted_get_set_remove() {
        let mut config = PluginConfig::from_toml_str("").unwrap();
        config.set("a.b.c", 5_i64);
        config.set("a.flag", true);
        assert_eq!(config.get_i64("a.b.c"), Some(5));
        assert!(config.get_bool_or("a.flag", false));
        assert_eq!(config.keys("a"), vec!["b".to_string(), "flag".to_string()]);
        assert!(config.remove("a.b.c").is_some());
        assert!(!config.contains("a.b.c"));
        assert_eq!(config.get_i64_or("missing", 9), 9);
    }

    #[test]
    fn float_accepts_integers() {
        let config = PluginConfig::from_toml_str("x = 2\ny = 1.5").unwrap();
        assert_eq!(config.get_f64("x"), Some(2.0));
        assert_eq!(config.get_f64("y"), Some(1.5));
    }

    #[test]
    fn existing_values_win_and_missing_defaults_are_added() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("c.toml"),
            "prefix = \"custom\"\n[limits]\nmax = 10\n",
        )
        .unwrap();
        let config = PluginConfig::open(&dir, "c.toml", DEFAULTS).unwrap();
        assert_eq!(config.get_str("prefix"), Some("custom"));
        assert_eq!(config.get_i64("limits.max"), Some(10));
        assert_eq!(config.get_i64("limits.ratio"), Some(2));
        let saved = fs::read_to_string(dir.join("c.toml")).unwrap();
        assert!(saved.contains("ratio"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_file_is_not_overwritten() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("bad.toml"), "this is = = not toml").unwrap();
        assert!(matches!(
            PluginConfig::open(&dir, "bad.toml", DEFAULTS),
            Err(ConfigError::Parse(_))
        ));
        assert_eq!(
            fs::read_to_string(dir.join("bad.toml")).unwrap(),
            "this is = = not toml"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn save_and_reload_roundtrip() {
        let dir = temp_dir();
        let mut config = PluginConfig::open(&dir, "r.toml", DEFAULTS).unwrap();
        config.set("limits.max", 42_i64);
        config.save().unwrap();
        let mut other = PluginConfig::open(&dir, "r.toml", DEFAULTS).unwrap();
        assert_eq!(other.get_i64("limits.max"), Some(42));
        config.set("limits.max", 1_i64);
        config.save().unwrap();
        other.reload().unwrap();
        assert_eq!(other.get_i64("limits.max"), Some(1));
        let _ = fs::remove_dir_all(dir);
    }
}
