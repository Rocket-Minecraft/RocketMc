use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

/// An event that occurs when a player touches a dropped item and is about to pick it up.
///
/// This fires before anything is inserted into the inventory, once the item's pickup delay has
/// elapsed. Cancelling it leaves the item on the ground and the inventory untouched. While the
/// player keeps overlapping the item it fires again every tick, as the touch itself does.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerAttemptPickupItemEvent {
    /// The player attempting the pickup.
    pub player: Arc<Player>,

    /// The entity ID of the dropped item.
    pub item_entity_id: i32,

    /// The registry key of the item (for example `minecraft:stone`).
    pub item_name: String,

    /// The number of items in the dropped stack.
    pub count: u32,
}

impl PlayerAttemptPickupItemEvent {
    /// Creates a new instance of `PlayerAttemptPickupItemEvent`.
    #[must_use]
    pub const fn new(
        player: Arc<Player>,
        item_entity_id: i32,
        item_name: String,
        count: u32,
    ) -> Self {
        Self {
            player,
            item_entity_id,
            item_name,
            count,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerAttemptPickupItemEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
