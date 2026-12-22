use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

use crate::entity::player::Player;

use super::PlayerEvent;

/// An event that occurs when a player is about to absorb an experience orb.
///
/// Cancelling it leaves the orb in the world. `amount` may be changed to
/// give a different amount of experience.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerPickupExperienceEvent {
    /// The player absorbing the orb.
    pub player: Arc<Player>,

    /// Experience points the orb carries.
    pub amount: i32,
}

impl PlayerPickupExperienceEvent {
    /// Creates a new instance of `PlayerPickupExperienceEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, amount: i32) -> Self {
        Self {
            player,
            amount,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerPickupExperienceEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
