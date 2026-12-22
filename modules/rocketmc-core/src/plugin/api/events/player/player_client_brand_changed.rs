use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::Event;
use std::sync::Arc;

/// An event that occurs when a playing client sends a brand different from the one it
/// announced during configuration (or a previous change). It is not cancellable.
#[derive(Event, Clone)]
pub struct PlayerClientBrandChangedEvent {
    /// The player whose client brand changed.
    pub player: Arc<Player>,

    /// The previously known brand, if any.
    pub old_brand: Option<String>,

    /// The new brand.
    pub new_brand: String,
}

impl PlayerClientBrandChangedEvent {
    /// Creates a new instance of `PlayerClientBrandChangedEvent`.
    #[must_use]
    pub const fn new(player: Arc<Player>, old_brand: Option<String>, new_brand: String) -> Self {
        Self {
            player,
            old_brand,
            new_brand,
        }
    }
}

impl PlayerEvent for PlayerClientBrandChangedEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
