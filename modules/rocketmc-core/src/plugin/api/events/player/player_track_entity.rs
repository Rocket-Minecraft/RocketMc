use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

/// An event that occurs when an entity is about to become visible to a player (the tracker
/// pairs them and sends the spawn packet).
///
/// Cancelling it keeps the entity hidden from that player. The tracker asks again on its next
/// update while the entity stays in range, so the event can fire repeatedly for a cancelled
/// pair. Blocking: it fires inside the tick, and only when a handler is registered.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerTrackEntityEvent {
    /// The player who would start seeing the entity.
    pub player: Arc<Player>,

    /// The entity ID of the entity that would be shown.
    pub entity_id: i32,

    /// The entity type's resource name, e.g. `zombie`.
    pub entity_type: String,
}

impl PlayerTrackEntityEvent {
    /// Creates a new instance of `PlayerTrackEntityEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, entity_id: i32, entity_type: String) -> Self {
        Self {
            player,
            entity_id,
            entity_type,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerTrackEntityEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
