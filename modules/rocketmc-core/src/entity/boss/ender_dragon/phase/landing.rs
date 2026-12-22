use super::{EnderDragonPhase, Phase};
use crate::entity::boss::ender_dragon::{EnderDragonEntity, Vector3Ext};
use rocketmc_util::math::vector3::Vector3;

/// Vanilla `LandingPhase`: descend onto the top of the podium and settle.
pub struct LandingPhase;

impl Phase for LandingPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::Landing
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        dragon.phase_state().path_target = None;
    }

    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let target = {
            let mut state = dragon.phase_state();
            if state.path_target.is_none() {
                let top = dragon.podium_top();
                state.path_target = Some(Vector3::new(
                    f64::from(top.0.x) + 0.5,
                    f64::from(top.0.y),
                    f64::from(top.0.z) + 0.5,
                ));
            }
            state.path_target
        };
        if target.is_some_and(|t| t.distance_squared(dragon.pos()) < 1.0) {
            // `SITTING_FLAMING.reset()`: the dragon gets a fresh set of flame attacks.
            dragon.phase_state().flame_attacks = 0;
            dragon.set_phase(EnderDragonPhase::SittingScanning);
        }
    }

    /// Landing needs a much higher vertical thrust so the dragon can drop onto the podium.
    fn max_y_acceleration(&self) -> f32 {
        1.5
    }

    fn yaw_acceleration(&self, dragon: &EnderDragonEntity) -> f32 {
        dragon.landing_yaw_acceleration()
    }
}
