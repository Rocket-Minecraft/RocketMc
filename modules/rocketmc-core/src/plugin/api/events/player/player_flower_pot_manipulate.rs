use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use rocketmc_util::math::position::BlockPos;
use std::sync::Arc;

use super::PlayerEvent;

/// An event that occurs when a player puts a plant into, or takes one out of,
/// a flower pot. Cancelling leaves the pot (and the player's item) unchanged.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerFlowerPotManipulateEvent {
    /// The player manipulating the pot.
    pub player: Arc<Player>,

    /// The position of the flower pot.
    pub block_pos: BlockPos,

    /// `true` when a plant is being placed, `false` when it is being taken out.
    pub placing: bool,
}

impl PlayerFlowerPotManipulateEvent {
    /// Creates a new instance of `PlayerFlowerPotManipulateEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, block_pos: BlockPos, placing: bool) -> Self {
        Self {
            player,
            block_pos,
            placing,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerFlowerPotManipulateEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
