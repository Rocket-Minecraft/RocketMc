//! Fluent [`ItemStack`] builder (Bukkit's `ItemStack` + `ItemMeta` in one place).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::{item_builder::ItemBuilder, Item};
//!
//! let sword = ItemBuilder::new(Item::DiamondSword)
//!     .name("&6Excalibur")
//!     .lore(["&7Forged in fire", "&7Right click to roar"])
//!     .build();
//! ```

use crate::{
    Enchantment, ItemAttributeModifier, ItemStack, item::IntoItemKey, messages::colorize,
    text::TextComponent,
};

/// Builder for [`ItemStack`]s with a display name, lore and enchantments.
pub struct ItemBuilder {
    key: String,
    count: u8,
    name: Option<TextComponent>,
    lore: Vec<TextComponent>,
    enchantments: Vec<(Enchantment, u32)>,
    custom_enchantments: Vec<(String, u32)>,
    attributes: Vec<ItemAttributeModifier>,
}

fn plain(text: &str) -> TextComponent {
    // Vanilla renders custom names/lore in italics unless explicitly disabled.
    colorize(text).italic(false)
}

impl ItemBuilder {
    /// Starts a builder for one item of the given type.
    #[must_use]
    pub fn new(item: impl IntoItemKey) -> Self {
        Self {
            key: item.into_item_key(),
            count: 1,
            name: None,
            lore: Vec::new(),
            enchantments: Vec::new(),
            custom_enchantments: Vec::new(),
            attributes: Vec::new(),
        }
    }

    /// Sets the stack size (clamped to at least 1).
    #[must_use]
    pub fn amount(mut self, count: u8) -> Self {
        self.count = count.max(1);
        self
    }

    /// Sets the display name (`&` colour codes allowed, non-italic).
    #[must_use]
    pub fn name(mut self, name: &str) -> Self {
        self.name = Some(plain(name));
        self
    }

    /// Sets the display name from a prebuilt component.
    #[must_use]
    pub fn name_component(mut self, name: TextComponent) -> Self {
        self.name = Some(name);
        self
    }

    /// Replaces the lore with the given lines (`&` colour codes allowed).
    #[must_use]
    pub fn lore<I, S>(mut self, lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        self.lore = lines.into_iter().map(|l| plain(l.as_ref())).collect();
        self
    }

    /// Appends one lore line.
    #[must_use]
    pub fn add_lore(mut self, line: &str) -> Self {
        self.lore.push(plain(line));
        self
    }

    /// Adds a vanilla enchantment.
    #[must_use]
    pub fn enchant(mut self, enchantment: Enchantment, level: u32) -> Self {
        self.enchantments.push((enchantment, level));
        self
    }

    /// Adds a plugin-registered custom enchantment by id.
    #[must_use]
    pub fn custom_enchant(mut self, enchantment_id: impl Into<String>, level: u32) -> Self {
        self.custom_enchantments
            .push((enchantment_id.into(), level));
        self
    }

    /// Adds an attribute modifier.
    #[must_use]
    pub fn attribute(mut self, modifier: ItemAttributeModifier) -> Self {
        self.attributes.push(modifier);
        self
    }

    /// Builds the [`ItemStack`].
    #[must_use]
    pub fn build(self) -> ItemStack {
        let stack = ItemStack::new(&self.key, self.count);
        if let Some(name) = self.name {
            stack.set_custom_name(Some(name));
        }
        if !self.lore.is_empty() {
            stack.set_lore(self.lore);
        }
        for (enchantment, level) in self.enchantments {
            stack.add_enchantment(enchantment, level);
        }
        for (id, level) in self.custom_enchantments {
            stack.add_custom_enchantment(id, level);
        }
        for modifier in self.attributes {
            stack.add_attribute_modifier(modifier);
        }
        stack
    }
}
