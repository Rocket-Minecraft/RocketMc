use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_macros::{Event, cancellable};
use rocketmc_util::math::position::BlockPos;
use std::sync::Arc;

/// An event that occurs when a player turns the page of a book on a lectern.
///
/// Fired only when the page would actually change (the new page is clamped to the book).
/// Cancelling it keeps the current page and emits no redstone pulse.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerLecternPageChangeEvent {
    /// The player turning the page.
    pub player: Arc<Player>,

    /// The position of the lectern.
    pub block_pos: BlockPos,

    /// The book item stack.
    pub book: ItemStack,

    /// How the page change was requested: `previous`, `next` or `jump`.
    pub change_type: String,

    /// The page currently shown (zero based).
    pub old_page: i32,

    /// The page that will be shown (zero based, already clamped).
    pub new_page: i32,
}

impl PlayerLecternPageChangeEvent {
    /// Creates a new instance of `PlayerLecternPageChangeEvent`.
    #[must_use]
    pub const fn new(
        player: Arc<Player>,
        block_pos: BlockPos,
        book: ItemStack,
        change_type: String,
        old_page: i32,
        new_page: i32,
    ) -> Self {
        Self {
            player,
            block_pos,
            book,
            change_type,
            old_page,
            new_page,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerLecternPageChangeEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
