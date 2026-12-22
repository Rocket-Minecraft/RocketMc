use super::{EnderDragonPhase, Phase};
use crate::entity::boss::ender_dragon::{EnderDragonEntity, Vector3Ext};
use rocketmc_util::math::vector3::Vector3;

/// Vanilla `DyingPhase`: a dragon that was killed in flight does not die on the
/// spot. Its health is held at 1 while it flies to the podium; within 10 blocks
/// of it (or beyond 150, or on hitting something) the health drops to 0 and the
/// death sequence in `EnderDragonEntity::update_post_death` takes over.
pub struct DyingPhase;

impl Phase for DyingPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::Dying
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        dragon.phase_state().path_target = None;
    }

    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let target = {
            let mut state = dragon.phase_state();
            if state.path_target.is_none() {
                let top = dragon.podium_top();
                // Vanilla `Vec3d.ofBottomCenter`.
                state.path_target = Some(Vector3::new(
                    f64::from(top.0.x) + 0.5,
                    f64::from(top.0.y),
                    f64::from(top.0.z) + 0.5,
                ));
            }
            state.path_target
        };
        let dist_sq = target.map_or(0.0, |t| t.distance_squared(dragon.pos()));
        let living = &dragon.mob_entity.living_entity;
        if !(100.0..=22500.0).contains(&dist_sq)
            || dragon.horizontal_collision()
            || dragon.vertical_collision()
        {
            living.set_health(0.0);
        } else {
            living.set_health(1.0);
        }
    }

    fn max_y_acceleration(&self) -> f32 {
        3.0
    }
}
