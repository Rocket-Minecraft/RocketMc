use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

/// An event that occurs when a player selects a recipe in a stonecutter (the container button click).
///
/// Cancelling it keeps the previously selected recipe and output. Only fired for a valid
/// selection (an input is present and the index is in range).
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerStonecutterRecipeSelectEvent {
    /// The player using the stonecutter.
    pub player: Arc<Player>,

    /// The index of the selected recipe in the list the client sees.
    pub recipe_index: i32,

    /// The item id of the selected recipe's result, e.g. `minecraft:stone_brick_slab`.
    pub result_item_id: String,

    /// The count of the selected recipe's result.
    pub result_count: i32,
}

impl PlayerStonecutterRecipeSelectEvent {
    /// Creates a new instance of `PlayerStonecutterRecipeSelectEvent`.
    #[must_use]
    pub const fn new(
        player: Arc<Player>,
        recipe_index: i32,
        result_item_id: String,
        result_count: i32,
    ) -> Self {
        Self {
            player,
            recipe_index,
            result_item_id,
            result_count,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerStonecutterRecipeSelectEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
