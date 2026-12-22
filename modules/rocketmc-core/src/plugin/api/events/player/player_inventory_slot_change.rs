use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::Event;
use std::sync::Arc;

/// An event that occurs when the item in one of a player's main inventory slots changes.
///
/// The change is detected once per player tick by comparing the 36 main inventory slots
/// (hotbar 0-8, storage 9-35) with the previous tick, so it covers clicks, pickups, drops,
/// crafting, commands and plugins. Armor and offhand are not included; armor has
/// `PlayerArmorChangeEvent`. One event fires per changed slot, lowest slot first. It is not
/// cancellable. A change and a revert inside one tick fires nothing.
#[derive(Event, Clone)]
pub struct PlayerInventorySlotChangeEvent {
    /// The player whose inventory changed.
    pub player: Arc<Player>,

    /// The main inventory slot index (0-35).
    pub slot: u32,

    /// The registry key of the item that was in the slot before (the air item when empty).
    pub old_item_name: String,

    /// The number of items in the slot before.
    pub old_count: u32,

    /// The registry key of the item that is in the slot now (the air item when empty).
    pub new_item_name: String,

    /// The number of items in the slot now.
    pub new_count: u32,
}

impl PlayerInventorySlotChangeEvent {
    /// Creates a new instance of `PlayerInventorySlotChangeEvent`.
    #[must_use]
    pub const fn new(
        player: Arc<Player>,
        slot: u32,
        old_item_name: String,
        old_count: u32,
        new_item_name: String,
        new_count: u32,
    ) -> Self {
        Self {
            player,
            slot,
            old_item_name,
            old_count,
            new_item_name,
            new_count,
        }
    }
}

impl PlayerEvent for PlayerInventorySlotChangeEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
