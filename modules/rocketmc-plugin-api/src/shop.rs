//! Item price lists for shop plugins, read from config.
//!
//! ```toml
//! [prices.diamond]
//! buy = 100.0
//! sell = 40.0
//! ```
//!
//! ```rust,ignore
//! let prices = PriceList::from_config(&config);
//! let cost = prices.quote_buy("minecraft:diamond", 3); // Some(300.0)
//! ```

use crate::config::PluginConfig;
use std::collections::BTreeMap;

/// Buy and sell prices for one item (either may be absent = not tradable that way).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Price {
    /// What the player pays per item.
    pub buy: Option<f64>,
    /// What the player receives per item.
    pub sell: Option<f64>,
}

/// Prices keyed by item name without the `minecraft:` prefix.
#[derive(Debug, Clone, Default)]
pub struct PriceList {
    prices: BTreeMap<String, Price>,
}

fn normalise(key: &str) -> String {
    key.trim()
        .to_lowercase()
        .trim_start_matches("minecraft:")
        .to_string()
}

impl PriceList {
    /// Reads every `[prices.<item>]` table (negative or non-finite prices are ignored).
    #[must_use]
    pub fn from_config(config: &PluginConfig) -> Self {
        let valid = |v: Option<f64>| v.filter(|p| p.is_finite() && *p >= 0.0);
        let mut prices = BTreeMap::new();
        for item in config.keys("prices") {
            let price = Price {
                buy: valid(config.get_f64(&format!("prices.{item}.buy"))),
                sell: valid(config.get_f64(&format!("prices.{item}.sell"))),
            };
            if price.buy.is_some() || price.sell.is_some() {
                prices.insert(normalise(&item), price);
            }
        }
        Self { prices }
    }

    /// Sets a price programmatically.
    pub fn set(&mut self, item: &str, price: Price) {
        self.prices.insert(normalise(item), price);
    }

    /// Looks up an item.
    #[must_use]
    pub fn get(&self, item: &str) -> Option<Price> {
        self.prices.get(&normalise(item)).copied()
    }

    /// Total cost to buy `amount`.
    #[must_use]
    pub fn quote_buy(&self, item: &str, amount: u32) -> Option<f64> {
        self.get(item)?.buy.map(|p| p * f64::from(amount))
    }

    /// Total payout for selling `amount`.
    #[must_use]
    pub fn quote_sell(&self, item: &str, amount: u32) -> Option<f64> {
        self.get(item)?.sell.map(|p| p * f64::from(amount))
    }

    /// Items with a price, sorted.
    #[must_use]
    pub fn items(&self) -> Vec<&str> {
        self.prices.keys().map(String::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_and_filters() {
        let c = PluginConfig::from_toml_str(
            "[prices.diamond]\nbuy = 100.0\nsell = 40.0\n[prices.dirt]\nsell = 0.5\n[prices.bad]\nbuy = -1.0\n",
        )
        .unwrap();
        let p = PriceList::from_config(&c);
        assert_eq!(p.quote_buy("minecraft:diamond", 3), Some(300.0));
        assert_eq!(p.quote_sell("DIAMOND", 2), Some(80.0));
        assert_eq!(p.quote_buy("dirt", 1), None);
        assert!(p.get("bad").is_none());
        assert_eq!(p.items(), vec!["diamond", "dirt"]);
    }
}
