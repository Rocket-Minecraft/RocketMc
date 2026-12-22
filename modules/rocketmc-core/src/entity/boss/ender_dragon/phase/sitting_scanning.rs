use super::{EnderDragonPhase, Phase, charging_player};
use crate::entity::boss::ender_dragon::{EnderDragonEntity, wrap_degrees};
use rocketmc_util::math::vector3::Vector3;

/// Vanilla `SittingScanningPhase`: the perched dragon turns to face a nearby
/// player. With one in range it attacks after ~1 s; with none for 5 s it
/// takes off (charging a player further away, if there is one).
pub struct SittingScanningPhase;

impl Phase for SittingScanningPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::SittingScanning
    }

    fn is_sitting_or_hovering(&self) -> bool {
        true
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        let mut state = dragon.phase_state();
        state.ticks = 0;
        state.path_target = None;
    }

    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let scanning_time = {
            let mut state = dragon.phase_state();
            state.ticks += 1;
            state.ticks
        };
        let pos = dragon.pos();

        let target = dragon.closest_attackable_player(pos, Some(20.0), |p| {
            (p.living_entity.entity.pos.load().y - pos.y).abs() <= 10.0
        });

        if let Some(target) = target {
            if scanning_time > 25 {
                dragon.set_phase(EnderDragonPhase::SittingAttacking);
                return;
            }
            let entity = &dragon.mob_entity.living_entity.entity;
            let target_pos = target.living_entity.entity.pos.load();
            let to_target = Vector3::new(target_pos.x - pos.x, 0.0, target_pos.z - pos.z);
            let yaw = entity.yaw.load();
            let yaw_rad = yaw.to_radians();
            let facing = Vector3::new(f64::from(yaw_rad.sin()), 0.0, -f64::from(yaw_rad.cos()));
            if to_target.length_squared() < 1e-12 {
                return;
            }
            let dot = to_target
                .normalize()
                .dot(&facing.normalize())
                .clamp(-1.0, 1.0);
            let angle = dot.acos().to_degrees() as f32 + 0.5;
            if !(0.0..=10.0).contains(&angle) {
                let head = dragon.head_pos();
                let dx = target_pos.x - head.x;
                let dz = target_pos.z - head.z;
                let turn = f64::from(wrap_degrees(180.0 - dx.atan2(dz).to_degrees() as f32 - yaw))
                    .clamp(-100.0, 100.0);
                let mut accel = dragon
                    .yaw_rot_accel
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *accel *= 0.8;
                let mut i = (dx.hypot(dz) as f32) + 1.0;
                let j = i;
                if i > 40.0 {
                    i = 40.0;
                }
                *accel += turn as f32 * (0.7 / i / j);
                entity.yaw.store(yaw + *accel);
            }
        } else if scanning_time >= 100 {
            let far = dragon.closest_attackable_player(pos, Some(150.0), |_| true);
            dragon.set_phase(EnderDragonPhase::Takeoff);
            if let Some(far) = far {
                dragon.set_phase(EnderDragonPhase::ChargingPlayer);
                charging_player::set_path_target(dragon, far.living_entity.entity.pos.load());
            }
        }
    }
}
