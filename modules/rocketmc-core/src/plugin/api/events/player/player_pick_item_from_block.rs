use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use rocketmc_util::math::position::BlockPos;
use std::sync::Arc;

use super::PlayerEvent;

/// An event that occurs when a player middle-clicks a block to pick it.
/// Cancelling ignores the pick.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerPickItemFromBlockEvent {
    /// The player picking the block.
    pub player: Arc<Player>,

    /// The position of the picked block.
    pub block_pos: BlockPos,
}

impl PlayerPickItemFromBlockEvent {
    /// Creates a new instance of `PlayerPickItemFromBlockEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, block_pos: BlockPos) -> Self {
        Self {
            player,
            block_pos,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerPickItemFromBlockEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
