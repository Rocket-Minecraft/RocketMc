//! Bukkit-style inventory helpers: `removeItem`, `addItem` with leftovers, free-slot counts.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::inventory_ext::PlayerInventoryExt;
//!
//! if player.take_items("minecraft:diamond", 5) == 5 { /* paid */ }
//! let left = player.give_items("minecraft:bread", 100); // items that did not fit
//! ```

use crate::{ItemStack, Player, item_builder::ItemBuilder};

/// Number of main inventory slots (hotbar + storage).
const MAIN_SLOTS: u32 = 36;

/// Extra inventory operations on [`Player`].
pub trait PlayerInventoryExt {
    /// Number of empty main-inventory slots.
    fn free_slots(&self) -> u32;

    /// Whether the main inventory has no empty slot.
    fn is_inventory_full(&self) -> bool {
        self.free_slots() == 0
    }

    /// Removes up to `amount` of `item_key` and returns how many were removed.
    fn take_items(&self, item_key: &str, amount: u32) -> u32;

    /// Removes exactly `amount` or nothing; returns whether it succeeded.
    fn take_items_exact(&self, item_key: &str, amount: u32) -> bool;

    /// Adds `amount` of `item_key` (stacking onto existing stacks first) and returns
    /// how many did not fit.
    fn give_items(&self, item_key: &str, amount: u32) -> u32;

    /// Adds a prepared stack into the first free slot; hands the stack back if full.
    fn give_stack(&self, stack: ItemStack) -> Result<(), ItemStack>;
}

impl PlayerInventoryExt for Player {
    fn free_slots(&self) -> u32 {
        let inv = self.get_inventory().as_inventory();
        let size = inv.get_size().min(MAIN_SLOTS);
        (0..size)
            .filter(|slot| inv.get_item(*slot).is_none())
            .count() as u32
    }

    fn take_items(&self, item_key: &str, amount: u32) -> u32 {
        let inv = self.get_inventory().as_inventory();
        let size = inv.get_size();
        let mut left = amount;
        for slot in 0..size {
            if left == 0 {
                break;
            }
            let Some(stack) = inv.get_item(slot) else {
                continue;
            };
            if wit_bindgen::block_on(stack.get_registry_key()) != item_key {
                continue;
            }
            let have = u32::from(wit_bindgen::block_on(stack.get_count()));
            if have <= left {
                inv.remove_item(slot);
                left -= have;
            } else {
                stack.set_count((have - left) as u8);
                inv.set_item(slot, Some(stack));
                left = 0;
            }
        }
        amount - left
    }

    fn take_items_exact(&self, item_key: &str, amount: u32) -> bool {
        if self.get_inventory().as_inventory().count_item(item_key) < amount {
            return false;
        }
        self.take_items(item_key, amount) == amount
    }

    fn give_items(&self, item_key: &str, amount: u32) -> u32 {
        let inv = self.get_inventory().as_inventory();
        let size = inv.get_size().min(MAIN_SLOTS);
        let mut left = amount;
        // Top up partial stacks first.
        for slot in 0..size {
            if left == 0 {
                break;
            }
            let Some(stack) = inv.get_item(slot) else {
                continue;
            };
            if wit_bindgen::block_on(stack.get_registry_key()) != item_key {
                continue;
            }
            let room = u32::from(
                wit_bindgen::block_on(stack.get_max_count())
                    .saturating_sub(wit_bindgen::block_on(stack.get_count())),
            );
            let add = room.min(left);
            if add > 0 {
                stack.set_count((u32::from(wit_bindgen::block_on(stack.get_count())) + add) as u8);
                inv.set_item(slot, Some(stack));
                left -= add;
            }
        }
        // Then fill empty slots.
        for slot in 0..size {
            if left == 0 {
                break;
            }
            if inv.get_item(slot).is_none() {
                let stack = ItemBuilder::new(item_key)
                    .amount(left.min(64) as u8)
                    .build();
                let put = u32::from(wit_bindgen::block_on(stack.get_count()));
                inv.set_item(slot, Some(stack));
                left -= put;
            }
        }
        left
    }

    fn give_stack(&self, stack: ItemStack) -> Result<(), ItemStack> {
        let inv = self.get_inventory().as_inventory();
        let size = inv.get_size().min(MAIN_SLOTS);
        for slot in 0..size {
            if inv.get_item(slot).is_none() {
                inv.set_item(slot, Some(stack));
                return Ok(());
            }
        }
        Err(stack)
    }
}
