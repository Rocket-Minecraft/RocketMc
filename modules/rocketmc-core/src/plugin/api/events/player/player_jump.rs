use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

use crate::entity::player::Player;

use super::PlayerEvent;

/// An event that occurs when a player jumps off the ground.
///
/// Cancelling it skips the server-side jump effects (exhaustion and the
/// jump statistic). The client already predicted the jump, so this does not
/// stop the movement itself.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerJumpEvent {
    /// The player who jumped.
    pub player: Arc<Player>,
}

impl PlayerJumpEvent {
    /// Creates a new instance of `PlayerJumpEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>) -> Self {
        Self {
            player,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerJumpEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
