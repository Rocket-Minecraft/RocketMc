use rocketmc_macros::Event;
use rocketmc_util::math::vector3::Vector3;
use std::sync::Arc;

use crate::{entity::player::Player, world::World};

use super::PlayerEvent;

/// An event that occurs after a player has fully respawned.
///
/// Unlike [`PlayerRespawnEvent`](super::player_respawn::PlayerRespawnEvent), which fires once
/// the destination is resolved and before the respawn packets are sent, this fires at the end of
/// the respawn, after the player has been repositioned, re-registered in the world and sent the
/// teleport. It is not cancellable.
#[derive(Event, Clone)]
pub struct PlayerPostRespawnEvent {
    /// The player who respawned.
    pub player: Arc<Player>,

    /// The world the player respawned into.
    pub respawned_world: Arc<World>,

    /// The position the player respawned at.
    pub position: Vector3<f64>,

    /// The yaw the player respawned with.
    pub yaw: f32,

    /// The pitch the player respawned with.
    pub pitch: f32,

    /// Whether the player kept their data (`true` when respawning while still alive).
    pub alive: bool,

    /// Whether the player respawned at their bed.
    pub is_bed_spawn: bool,

    /// Whether the player respawned at a respawn anchor.
    pub is_anchor_spawn: bool,

    /// Whether the player had a respawn point set but it could not be used (missing or
    /// obstructed bed, or an uncharged or obstructed anchor), so the world spawn was used.
    pub is_missing_respawn_block: bool,
}

impl PlayerPostRespawnEvent {
    /// Creates a new instance of `PlayerPostRespawnEvent`.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        player: Arc<Player>,
        respawned_world: Arc<World>,
        position: Vector3<f64>,
        yaw: f32,
        pitch: f32,
        alive: bool,
        is_bed_spawn: bool,
        is_anchor_spawn: bool,
        is_missing_respawn_block: bool,
    ) -> Self {
        Self {
            player,
            respawned_world,
            position,
            yaw,
            pitch,
            alive,
            is_bed_spawn,
            is_anchor_spawn,
            is_missing_respawn_block,
        }
    }
}

impl PlayerEvent for PlayerPostRespawnEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
