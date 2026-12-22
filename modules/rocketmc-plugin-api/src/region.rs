//! Named protection regions with boolean flags (WorldGuard-lite).
//!
//! ```rust,ignore
//! let mut regions = RegionManager::open(ctx.get_data_folder())?;
//! regions.define("spawn", "world", Cuboid::new(a, b))?;
//! regions.set_flag("spawn", "pvp", false)?;
//! if !regions.flag_at("world", block, "build", true) { /* cancel the break event */ }
//! ```

use crate::{
    config::{ConfigError, PluginConfig},
    geometry::{BlockVec, Cuboid},
};
use std::{collections::BTreeMap, path::Path};

/// A cuboid area in one world with flags and a priority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    /// Unique region name.
    pub name: String,
    /// World name.
    pub world: String,
    /// Covered blocks.
    pub area: Cuboid,
    /// Higher priority regions win when regions overlap.
    pub priority: i32,
    /// Flag values (`build`, `pvp`, ...).
    pub flags: BTreeMap<String, bool>,
}

fn fmt_vec(v: BlockVec) -> String {
    format!("{},{},{}", v.x, v.y, v.z)
}

fn parse_vec(s: &str) -> Option<BlockVec> {
    let mut it = s.split(',').map(|p| p.trim().parse::<i32>());
    let (x, y, z) = (it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?);
    it.next().is_none().then(|| BlockVec::new(x, y, z))
}

/// All regions, optionally persisted in `regions.toml`.
pub struct RegionManager {
    regions: BTreeMap<String, Region>,
    config: Option<PluginConfig>,
}

impl RegionManager {
    /// An in-memory manager that is never saved.
    #[must_use]
    pub fn in_memory() -> Self {
        Self {
            regions: BTreeMap::new(),
            config: None,
        }
    }

    /// Loads (or creates) `regions.toml` in `folder`.
    ///
    /// # Errors
    /// Fails if the file cannot be read, written or parsed.
    pub fn open(folder: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let config = PluginConfig::open(folder, "regions.toml", "[regions]\n")?;
        let mut regions = BTreeMap::new();
        for name in config.keys("regions") {
            let base = format!("regions.{name}");
            let (Some(min), Some(max)) = (
                config.get_str(&format!("{base}.min")).and_then(parse_vec),
                config.get_str(&format!("{base}.max")).and_then(parse_vec),
            ) else {
                continue;
            };
            let flags = config
                .keys(&format!("{base}.flags"))
                .into_iter()
                .filter_map(|f| {
                    config
                        .get_bool(&format!("{base}.flags.{f}"))
                        .map(|v| (f, v))
                })
                .collect();
            regions.insert(
                name.clone(),
                Region {
                    name,
                    world: config.get_string_or(&format!("{base}.world"), "world"),
                    area: Cuboid::new(min, max),
                    priority: config.get_i64_or(&format!("{base}.priority"), 0) as i32,
                    flags,
                },
            );
        }
        Ok(Self {
            regions,
            config: Some(config),
        })
    }

    fn persist(&mut self, name: &str) -> Result<(), ConfigError> {
        let Some(config) = self.config.as_mut() else {
            return Ok(());
        };
        let base = format!("regions.{name}");
        config.remove(&base);
        if let Some(r) = self.regions.get(name) {
            config.set(&format!("{base}.world"), r.world.clone());
            config.set(&format!("{base}.min"), fmt_vec(r.area.min));
            config.set(&format!("{base}.max"), fmt_vec(r.area.max));
            config.set(&format!("{base}.priority"), i64::from(r.priority));
            for (flag, value) in &r.flags {
                config.set(&format!("{base}.flags.{flag}"), *value);
            }
        }
        config.save()
    }

    /// Creates or redefines a region (keeps existing flags and priority).
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn define(&mut self, name: &str, world: &str, area: Cuboid) -> Result<(), ConfigError> {
        let key = name.to_lowercase();
        let entry = self.regions.entry(key.clone()).or_insert_with(|| Region {
            name: key.clone(),
            world: world.to_string(),
            area,
            priority: 0,
            flags: BTreeMap::new(),
        });
        entry.world = world.to_string();
        entry.area = area;
        self.persist(&key)
    }

    /// Deletes a region; returns whether it existed.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn remove(&mut self, name: &str) -> Result<bool, ConfigError> {
        let key = name.to_lowercase();
        let had = self.regions.remove(&key).is_some();
        if had {
            self.persist(&key)?;
        }
        Ok(had)
    }

    /// Looks up a region by name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Region> {
        self.regions.get(&name.to_lowercase())
    }

    /// All regions.
    pub fn iter(&self) -> impl Iterator<Item = &Region> {
        self.regions.values()
    }

    /// Sets a flag. Returns `Ok(false)` if the region does not exist.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn set_flag(&mut self, name: &str, flag: &str, value: bool) -> Result<bool, ConfigError> {
        let key = name.to_lowercase();
        let Some(region) = self.regions.get_mut(&key) else {
            return Ok(false);
        };
        region.flags.insert(flag.to_lowercase(), value);
        self.persist(&key)?;
        Ok(true)
    }

    /// Sets the priority. Returns `Ok(false)` if the region does not exist.
    ///
    /// # Errors
    /// Fails if the file cannot be written.
    pub fn set_priority(&mut self, name: &str, priority: i32) -> Result<bool, ConfigError> {
        let key = name.to_lowercase();
        let Some(region) = self.regions.get_mut(&key) else {
            return Ok(false);
        };
        region.priority = priority;
        self.persist(&key)?;
        Ok(true)
    }

    /// Regions containing the block, highest priority first.
    #[must_use]
    pub fn at(&self, world: &str, pos: BlockVec) -> Vec<&Region> {
        let mut found: Vec<&Region> = self
            .regions
            .values()
            .filter(|r| r.world == world && r.area.contains(pos))
            .collect();
        found.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.name.cmp(&b.name))
        });
        found
    }

    /// Effective flag at a block: the highest-priority region that sets it, else `default`.
    #[must_use]
    pub fn flag_at(&self, world: &str, pos: BlockVec, flag: &str, default: bool) -> bool {
        let flag = flag.to_lowercase();
        self.at(world, pos)
            .into_iter()
            .find_map(|r| r.flags.get(&flag).copied())
            .unwrap_or(default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_and_flags() {
        let mut m = RegionManager::in_memory();
        let big = Cuboid::new(BlockVec::new(0, 0, 0), BlockVec::new(100, 100, 100));
        let small = Cuboid::new(BlockVec::new(10, 0, 10), BlockVec::new(20, 100, 20));
        m.define("Spawn", "w", big).unwrap();
        m.define("shop", "w", small).unwrap();
        m.set_flag("spawn", "build", false).unwrap();
        m.set_flag("shop", "build", true).unwrap();
        m.set_priority("shop", 5).unwrap();
        assert!(m.flag_at("w", BlockVec::new(15, 5, 15), "build", false));
        assert!(!m.flag_at("w", BlockVec::new(50, 5, 50), "build", true));
        assert!(m.flag_at("w", BlockVec::new(500, 5, 5), "build", true));
        assert!(m.flag_at("other", BlockVec::new(15, 5, 15), "build", true));
        assert_eq!(m.at("w", BlockVec::new(15, 5, 15))[0].name, "shop");
    }

    #[test]
    fn persists_round_trip() {
        let dir = std::env::temp_dir().join(format!("rmc-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        {
            let mut m = RegionManager::open(&dir).unwrap();
            m.define(
                "a",
                "w",
                Cuboid::new(BlockVec::new(-5, 0, 0), BlockVec::new(5, 9, 9)),
            )
            .unwrap();
            m.set_flag("a", "pvp", false).unwrap();
            m.set_priority("a", 3).unwrap();
        }
        let m = RegionManager::open(&dir).unwrap();
        let r = m.get("A").unwrap();
        assert_eq!(
            (r.priority, r.flags.get("pvp").copied(), r.area.min.x),
            (3, Some(false), -5)
        );
        let mut m = m;
        assert!(m.remove("a").unwrap());
        assert!(RegionManager::open(&dir).unwrap().get("a").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
