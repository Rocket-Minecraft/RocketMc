use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::Event;
use std::sync::Arc;

/// An event that occurs when the item in one of a player's armor slots changes.
///
/// The change is detected once per player tick by comparing the four armor slots with the
/// previous tick, so it covers every way armor can change (inventory clicks, shift-click,
/// right-click equipping, dispensers, commands, plugins and breaking). If several slots change
/// in the same tick, one event fires per slot, head first. It is not cancellable. It does not
/// fire for the armor a player joins with.
#[derive(Event, Clone)]
pub struct PlayerArmorChangeEvent {
    /// The player whose armor changed.
    pub player: Arc<Player>,

    /// The armor slot that changed: `head`, `chest`, `legs` or `feet`.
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

impl PlayerArmorChangeEvent {
    /// Creates a new instance of `PlayerArmorChangeEvent`.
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

impl PlayerEvent for PlayerArmorChangeEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
