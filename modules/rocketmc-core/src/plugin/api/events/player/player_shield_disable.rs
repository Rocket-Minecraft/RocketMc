use super::PlayerEvent;
use crate::entity::player::Player;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

/// An event that occurs when an attack that was blocked by a player's shield disables it
/// (an axe, a warden, a mob holding an axe), putting the shield on cooldown.
///
/// Cancelling it keeps the shield raised with no cooldown. Setting `cooldown_ticks` to `0` or
/// less has the same effect. Fired after the blocked hit's damage, knockback and durability
/// loss were already applied.
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerShieldDisableEvent {
    /// The player whose shield is being disabled.
    pub player: Arc<Player>,

    /// The entity ID of the attacker, if any.
    pub attacker_entity_id: Option<i32>,

    /// The cooldown, in ticks, that will be put on the shield item.
    pub cooldown_ticks: i32,
}

impl PlayerShieldDisableEvent {
    /// Creates a new instance of `PlayerShieldDisableEvent`.
    #[must_use]
    pub const fn new(
        player: Arc<Player>,
        attacker_entity_id: Option<i32>,
        cooldown_ticks: i32,
    ) -> Self {
        Self {
            player,
            attacker_entity_id,
            cooldown_ticks,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerShieldDisableEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
