use super::{EnderDragonPhase, Phase};
use crate::entity::boss::ender_dragon::{EnderDragonEntity, Vector3Ext};
use rocketmc_util::math::vector3::Vector3;

/// Vanilla `ChargingPlayerPhase`: dive at a fixed position (where a player
/// stood when the dragon took off) and return to the pattern soon after.
pub struct ChargingPlayerPhase;

impl Phase for ChargingPlayerPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::ChargingPlayer
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        let mut state = dragon.phase_state();
        state.path_target = None;
        state.charging_ticks = 0;
    }

    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let (target, charging) = {
            let state = dragon.phase_state();
            (state.path_target, state.charging_ticks)
        };
        let Some(target) = target else {
            dragon.set_phase(EnderDragonPhase::HoldingPattern);
            return;
        };

        if charging > 0 {
            let leave = {
                let mut state = dragon.phase_state();
                let t = state.charging_ticks;
                state.charging_ticks += 1;
                t >= 10
            };
            if leave {
                dragon.set_phase(EnderDragonPhase::HoldingPattern);
                return;
            }
        }

        let dist_sq = target.distance_squared(dragon.pos());
        if !(100.0..=22500.0).contains(&dist_sq)
            || dragon.horizontal_collision()
            || dragon.vertical_collision()
        {
            dragon.phase_state().charging_ticks += 1;
        }
    }

    fn max_y_acceleration(&self) -> f32 {
        3.0
    }
}

/// Vanilla `ChargingPlayerPhase.setPathTarget`. Call after switching to the
/// phase, since `begin` clears the target.
pub(super) fn set_path_target(dragon: &EnderDragonEntity, target: Vector3<f64>) {
    dragon.phase_state().path_target = Some(target);
}
