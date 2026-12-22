//! Kits: named item bundles with a cooldown, loaded from config.
//!
//! ```toml
//! [kits.starter]
//! cooldown = "1d"
//! items = ["bread:16", "stone_sword", "minecraft:torch:32"]
//! ```
//!
//! ```rust,ignore
//! let kits = KitSet::from_config(&config);
//! if let Some(kit) = kits.get("starter") { let leftover = kit.give(&player); }
//! ```

use crate::{
    Player, bukkit::PlayerBukkitExt, config::PluginConfig, item_builder::ItemBuilder,
    time::parse_duration,
};
use std::{collections::BTreeMap, time::Duration};

/// One kit entry: an item key and amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KitItem {
    /// Registry key, e.g. `minecraft:bread`.
    pub key: String,
    /// Total amount (split into stacks of up to 64 when given).
    pub amount: u32,
}

impl KitItem {
    /// Parses `item`, `item:amount` or `namespace:item:amount`.
    #[must_use]
    pub fn parse(spec: &str) -> Option<Self> {
        let spec = spec.trim();
        if spec.is_empty() {
            return None;
        }
        let parts: Vec<&str> = spec.split(':').collect();
        let (name, amount) = match parts.as_slice() {
            [n] => ((*n).to_string(), 1),
            [n, a] if a.parse::<u32>().is_ok() => ((*n).to_string(), a.parse().ok()?),
            [ns, n] => (format!("{ns}:{n}"), 1),
            [ns, n, a] => (format!("{ns}:{n}"), a.parse().ok()?),
            _ => return None,
        };
        let key = if name.contains(':') {
            name
        } else {
            format!("minecraft:{name}")
        };
        (amount > 0).then_some(Self { key, amount })
    }
}

/// A named set of items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kit {
    /// Kit name.
    pub name: String,
    /// Items handed out.
    pub items: Vec<KitItem>,
    /// Time between uses (zero = no cooldown).
    pub cooldown: Duration,
}

impl Kit {
    /// Gives the kit; returns the number of items that did not fit.
    pub fn give(&self, player: &Player) -> u32 {
        let mut leftover = 0;
        for item in &self.items {
            let mut remaining = item.amount;
            while remaining > 0 {
                let stack = remaining.min(64);
                remaining -= stack;
                if player
                    .give_item(
                        ItemBuilder::new(item.key.as_str())
                            .amount(stack as u8)
                            .build(),
                    )
                    .is_err()
                {
                    leftover += stack;
                }
            }
        }
        leftover
    }
}

/// All kits from a config.
#[derive(Debug, Clone, Default)]
pub struct KitSet {
    kits: BTreeMap<String, Kit>,
}

impl KitSet {
    /// Reads every `[kits.<name>]` table. Unparseable items are skipped.
    #[must_use]
    pub fn from_config(config: &PluginConfig) -> Self {
        let mut kits = BTreeMap::new();
        for name in config.keys("kits") {
            let items = config
                .get_string_list(&format!("kits.{name}.items"))
                .unwrap_or_default()
                .iter()
                .filter_map(|s| KitItem::parse(s))
                .collect();
            let cooldown = config
                .get_str(&format!("kits.{name}.cooldown"))
                .and_then(|s| parse_duration(s).ok())
                .unwrap_or(Duration::ZERO);
            kits.insert(
                name.to_lowercase(),
                Kit {
                    name,
                    items,
                    cooldown,
                },
            );
        }
        Self { kits }
    }

    /// Looks up a kit by name (case-insensitive).
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Kit> {
        self.kits.get(&name.to_lowercase())
    }

    /// Kit names.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.kits.values().map(|k| k.name.as_str()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_item_specs() {
        let k = |s| KitItem::parse(s);
        assert_eq!(
            k("bread:16"),
            Some(KitItem {
                key: "minecraft:bread".into(),
                amount: 16
            })
        );
        assert_eq!(
            k("stone_sword"),
            Some(KitItem {
                key: "minecraft:stone_sword".into(),
                amount: 1
            })
        );
        assert_eq!(
            k("my:thing:3"),
            Some(KitItem {
                key: "my:thing".into(),
                amount: 3
            })
        );
        assert_eq!(
            k("my:thing"),
            Some(KitItem {
                key: "my:thing".into(),
                amount: 1
            })
        );
        assert_eq!(k("bread:0"), None);
        assert_eq!(k(""), None);
    }

    #[test]
    fn loads_from_config() {
        let c = PluginConfig::from_toml_str(
            "[kits.Starter]\ncooldown = \"1h\"\nitems = [\"bread:2\", \"???:x:y\"]\n",
        )
        .unwrap();
        let kits = KitSet::from_config(&c);
        let kit = kits.get("starter").unwrap();
        assert_eq!(kit.cooldown, Duration::from_secs(3600));
        assert_eq!(kit.items.len(), 1);
        assert_eq!(kits.names(), vec!["Starter"]);
    }
}
