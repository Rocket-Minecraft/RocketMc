use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

/// An event that occurs when a spectating player stops spectating an entity (sneaking, `/spectate` with no target, or the target disappearing).
///
/// Cancelling it keeps the camera where it is. Cancel is honoured for the player's own actions
/// (click, sneak, command); it is ignored when the target disappears or the game mode changes.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerStopSpectatingEntityEvent {
    /// The spectating player.
    pub player: Arc<Player>,

    /// The entity ID the player was spectating.
    pub target_entity_id: i32,
}

impl PlayerStopSpectatingEntityEvent {
    /// Creates a new instance of `PlayerStopSpectatingEntityEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, target_entity_id: i32) -> Self {
        Self {
            player,
            target_entity_id,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerStopSpectatingEntityEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
