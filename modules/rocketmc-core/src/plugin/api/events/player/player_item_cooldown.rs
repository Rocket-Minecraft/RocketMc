use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

use super::PlayerEvent;

/// An event that occurs when an item cooldown is about to start for a player.
/// `duration` (in ticks) can be changed by handlers; cancelling skips the
/// cooldown entirely.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerItemCooldownEvent {
    /// The player the cooldown applies to.
    pub player: Arc<Player>,

    /// The cooldown group (usually an item or cooldown-group key).
    pub group: String,

    /// The cooldown length in ticks.
    pub duration: i32,
}

impl PlayerItemCooldownEvent {
    /// Creates a new instance of `PlayerItemCooldownEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, group: String, duration: i32) -> Self {
        Self {
            player,
            group,
            duration,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerItemCooldownEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
