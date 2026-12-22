use crate::entity::player::Player;
use rocketmc_macros::Event;
use rocketmc_util::math::position::BlockPos;
use std::sync::Arc;

use super::PlayerEvent;

/// An event that occurs when a player fails to enter a bed.
#[derive(Event, Clone)]
pub struct PlayerBedFailEnterEvent {
    /// The player that tried to sleep.
    pub player: Arc<Player>,

    /// The position of the bed.
    pub bed_pos: BlockPos,

    /// Why entering failed: `not_possible_now`, `obstructed`, `too_far_away`,
    /// `not_safe` or `other_problem`.
    pub reason: String,
}

impl PlayerBedFailEnterEvent {
    /// Creates a new instance of `PlayerBedFailEnterEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, bed_pos: BlockPos, reason: String) -> Self {
        Self {
            player,
            bed_pos,
            reason,
        }
    }
}

impl PlayerEvent for PlayerBedFailEnterEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
