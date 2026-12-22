//! Teleport helpers: read a player's [`Location`], teleport to one, and teleport after a
//! warm-up that cancels when the player moves (the classic `/home` delay).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::teleport::{PlayerLocationExt, teleport_with_warmup};
//!
//! let here = player.location();
//! teleport_with_warmup(&player, spawn, 3, true);
//! ```

use crate::{
    Player, Server,
    bukkit::PlayerBukkitExt,
    location::Location,
    tasks::{TaskHandle, run_countdown},
    uuid::Uuid,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// How far (in blocks) a player may drift during a warm-up before it is cancelled.
pub const WARMUP_MOVE_TOLERANCE: f64 = 0.5;

/// [`Location`] conversions for [`Player`].
pub trait PlayerLocationExt {
    /// The player's current location (world name, position, rotation).
    fn location(&self) -> Location;

    /// Teleports to `location`; returns `false` if the world is not loaded.
    fn teleport_to_location(&self, server: &Server, location: &Location) -> bool;
}

impl PlayerLocationExt for Player {
    fn location(&self) -> Location {
        let (x, y, z) = self.get_position();
        Location::new(self.get_world().get_name(), x, y, z)
            .with_rotation(self.get_yaw(), self.get_pitch())
    }

    fn teleport_to_location(&self, server: &Server, location: &Location) -> bool {
        let Some(world) = server.get_world_by_name(&location.world) else {
            return false;
        };
        self.teleport_world(
            world,
            (location.pos.x, location.pos.y, location.pos.z),
            Some(location.yaw),
            Some(location.pitch),
        );
        true
    }
}

/// Teleports `player` to `destination` after `seconds`, showing an action-bar countdown.
///
/// With `cancel_on_move` the teleport is aborted if the player moves more than
/// [`WARMUP_MOVE_TOLERANCE`] blocks. Returns the task handle so callers can cancel early.
/// A delay of `0` seconds still runs on the next scheduler pass.
pub fn teleport_with_warmup(
    player: &Player,
    destination: Location,
    seconds: u32,
    cancel_on_move: bool,
) -> TaskHandle {
    let id = player.get_id();
    let (high, low) = (id.high, id.low);
    let start = player.get_position();
    let cancelled = Arc::new(AtomicBool::new(false));
    let tick_flag = Arc::clone(&cancelled);
    let finish_flag = Arc::clone(&cancelled);

    run_countdown(
        seconds,
        move |server, left| {
            if tick_flag.load(Ordering::SeqCst) {
                return;
            }
            let Some(player) = server.get_player_by_uuid(Uuid { high, low }) else {
                tick_flag.store(true, Ordering::SeqCst);
                return;
            };
            if cancel_on_move && moved_too_far(start, player.get_position()) {
                tick_flag.store(true, Ordering::SeqCst);
                player.send_action_bar("&cTeleport cancelled: you moved");
                return;
            }
            player.send_action_bar(&format!("&eTeleporting in &6{left}&es..."));
        },
        move |server| {
            if finish_flag.swap(true, Ordering::SeqCst) {
                return;
            }
            if let Some(player) = server.get_player_by_uuid(Uuid { high, low }) {
                if player.teleport_to_location(&server, &destination) {
                    player.send_action_bar("&aTeleported!");
                } else {
                    player.send_message("&cThat world is not loaded.");
                }
            }
        },
    )
}

/// Whether `now` is further than the warm-up tolerance from `start`.
#[must_use]
pub fn moved_too_far(start: (f64, f64, f64), now: (f64, f64, f64)) -> bool {
    let d = (now.0 - start.0).powi(2) + (now.1 - start.1).powi(2) + (now.2 - start.2).powi(2);
    d > WARMUP_MOVE_TOLERANCE * WARMUP_MOVE_TOLERANCE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_tolerance() {
        assert!(!moved_too_far((0.0, 64.0, 0.0), (0.3, 64.0, 0.3)));
        assert!(moved_too_far((0.0, 64.0, 0.0), (1.0, 64.0, 0.0)));
    }
}
