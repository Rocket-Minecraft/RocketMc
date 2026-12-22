use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

/// An event that occurs when a player selects a banner pattern in a loom (the container button click).
///
/// Cancelling it keeps the previously selected pattern and output. Only fired for a valid
/// selection (the index is in range of the patterns currently offered).
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerLoomPatternSelectEvent {
    /// The player using the loom.
    pub player: Arc<Player>,

    /// The index of the selected pattern in the list the client sees.
    pub pattern_index: i32,

    /// The id of the selected banner pattern, e.g. `minecraft:creeper`.
    pub pattern: String,
}

impl PlayerLoomPatternSelectEvent {
    /// Creates a new instance of `PlayerLoomPatternSelectEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, pattern_index: i32, pattern: String) -> Self {
        Self {
            player,
            pattern_index,
            pattern,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerLoomPatternSelectEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
