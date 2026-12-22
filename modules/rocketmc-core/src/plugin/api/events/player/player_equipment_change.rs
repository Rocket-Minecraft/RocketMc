use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::Event;
use std::sync::Arc;

/// An event that occurs when the item a player holds in the main hand or offhand changes.
///
/// The change is detected once per player tick by comparing the main hand (the selected hotbar
/// slot) and the offhand with the previous tick, so it also fires when the player scrolls to a
/// different hotbar slot holding a different item. Armor has `PlayerArmorChangeEvent`. If both
/// hands change in the same tick, one event fires per hand, main hand first. It is not
/// cancellable and does not fire on the player's first tick.
#[derive(Event, Clone)]
pub struct PlayerEquipmentChangeEvent {
    /// The player whose armor changed.
    pub player: Arc<Player>,

    /// The hand that changed: `mainhand` or `offhand`.
    pub slot: String,

    /// The registry key of the item that was in the slot before (the air item when empty).
    pub old_item_name: String,

    /// The number of items in the slot before.
    pub old_count: u32,

    /// The registry key of the item that is in the slot now (the air item when empty).
    pub new_item_name: String,

    /// The number of items in the slot now.
    pub new_count: u32,
}

impl PlayerEquipmentChangeEvent {
    /// Creates a new instance of `PlayerEquipmentChangeEvent`.
    #[must_use]
    pub const fn new(
        player: Arc<Player>,
        slot: String,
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

impl PlayerEvent for PlayerEquipmentChangeEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
