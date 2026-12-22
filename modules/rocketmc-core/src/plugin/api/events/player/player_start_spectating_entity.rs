use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

/// An event that occurs when a spectating player starts spectating an entity (clicking it, the teleport menu, or `/spectate`), including switching from one target to another.
///
/// Cancelling it keeps the camera where it is. Cancel is honoured for the player's own actions
/// (click, sneak, command); it is ignored when the target disappears or the game mode changes.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerStartSpectatingEntityEvent {
    /// The spectating player.
    pub player: Arc<Player>,

    /// The entity ID the player was already spectating, if any.
    pub current_target_entity_id: Option<i32>,

    /// The entity ID the player is about to spectate.
    pub new_target_entity_id: i32,
}

impl PlayerStartSpectatingEntityEvent {
    /// Creates a new instance of `PlayerStartSpectatingEntityEvent`.
    #[must_use]
    pub const fn new(
        player: Arc<Player>,
        current_target_entity_id: Option<i32>,
        new_target_entity_id: i32,
    ) -> Self {
        Self {
            player,
            current_target_entity_id,
            new_target_entity_id,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerStartSpectatingEntityEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
