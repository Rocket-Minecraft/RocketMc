use super::{EnderDragonPhase, Phase, follow_path};
use crate::entity::Entity;
use crate::entity::boss::ender_dragon::{DragonNode, EnderDragonEntity, Vector3Ext};
use crate::entity::player::Player;
use crate::entity::projectile::dragon_fireball::DragonFireballEntity;
use rocketmc_data::entity::EntityType;
use rocketmc_data::world::WorldEvent;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use std::sync::Arc;
use uuid::Uuid;

/// Vanilla `StrafePlayerPhase`: fly towards a player and spit a dragon
/// fireball at them.
pub struct StrafePlayerPhase;

impl Phase for StrafePlayerPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::StrafePlayer
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        let mut state = dragon.phase_state();
        state.seen_target_times = 0;
        state.path = None;
        state.path_target = None;
        state.strafe_target = None;
    }

    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let world = dragon.mob_entity.living_entity.entity.world.load();
        let target_uuid = dragon.phase_state().strafe_target;
        let target = target_uuid.and_then(|id| world.get_player_by_uuid(id));
        let Some(target) = target else {
            dragon.set_phase(EnderDragonPhase::HoldingPattern);
            return;
        };

        let pos = dragon.pos();
        let target_pos = target.living_entity.entity.pos.load();

        {
            let mut state = dragon.phase_state();
            if state
                .path
                .as_ref()
                .is_some_and(super::super::DragonPath::is_finished)
            {
                let dx = target_pos.x - pos.x;
                let dz = target_pos.z - pos.z;
                let h = dx.hypot(dz);
                let y_offset = (0.4 + h / 80.0 - 1.0).min(10.0);
                state.path_target = Some(Vector3::new(
                    target_pos.x,
                    target_pos.y + y_offset,
                    target_pos.z,
                ));
            }
        }

        let path_target = dragon.phase_state().path_target;
        let dist_sq = path_target.map_or(0.0, |t| t.distance_squared(pos));
        if (100.0..=22500.0).contains(&dist_sq)
            && !dragon.horizontal_collision()
            && !dragon.vertical_collision()
        {
            // still on the way
        } else {
            update_path(dragon);
        }

        if target_pos.distance_squared(pos) < 4096.0 {
            let can_see = dragon
                .mob_entity
                .living_entity
                .entity
                .has_line_of_sight(&target.living_entity.entity);
            if can_see {
                let seen = {
                    let mut state = dragon.phase_state();
                    state.seen_target_times += 1;
                    state.seen_target_times
                };
                let to_target = Vector3::new(target_pos.x - pos.x, 0.0, target_pos.z - pos.z);
                let yaw = dragon.mob_entity.living_entity.entity.yaw.load();
                let yaw_rad = yaw * (std::f32::consts::PI / 180.0);
                let facing = Vector3::new(f64::from(yaw_rad.sin()), 0.0, -f64::from(yaw_rad.cos()));
                let angle = if to_target.length_squared() > 1e-12 && facing.length_squared() > 1e-12
                {
                    let dot = to_target
                        .normalize()
                        .dot(&facing.normalize())
                        .clamp(-1.0, 1.0);
                    (dot.acos().to_degrees() as f32) + 0.5
                } else {
                    f32::MAX
                };
                if seen >= 5 && (0.0..10.0).contains(&angle) {
                    shoot_fireball(dragon, &target);
                    {
                        let mut state = dragon.phase_state();
                        state.seen_target_times = 0;
                        if let Some(path) = state.path.as_mut() {
                            path.finish();
                        }
                    }
                    dragon.set_phase(EnderDragonPhase::HoldingPattern);
                }
            } else {
                let mut state = dragon.phase_state();
                if state.seen_target_times > 0 {
                    state.seen_target_times -= 1;
                }
            }
        } else {
            let mut state = dragon.phase_state();
            if state.seen_target_times > 0 {
                state.seen_target_times -= 1;
            }
        }
    }
}

fn shoot_fireball(dragon: &EnderDragonEntity, target: &Arc<Player>) {
    let living = &dragon.mob_entity.living_entity;
    let world = living.entity.world.load();
    let yaw = living.entity.yaw.load();
    let yaw_rad = yaw * (std::f32::consts::PI / 180.0);
    // Vanilla `getViewVector(1.0)`; the head sits on the opposite side of it.
    let look = Vector3::new(-f64::from(yaw_rad.sin()), 0.0, f64::from(yaw_rad.cos()));
    let head = dragon.head_pos();
    let spawn = Vector3::new(head.x - look.x, dragon.head_body_y() + 0.5, head.z - look.z);

    let target_entity = &target.living_entity.entity;
    let target_pos = target_entity.pos.load();
    let aim = Vector3::new(
        target_pos.x - spawn.x,
        target_pos.y + f64::from(target_entity.height()) * 0.5 - spawn.y,
        target_pos.z - spawn.z,
    );
    if aim.length_squared() < 1e-12 {
        return;
    }
    let aim = aim.normalize();

    let entity = Entity::from_uuid(
        Uuid::new_v4(),
        (*world).clone(),
        spawn,
        &EntityType::DRAGON_FIREBALL,
    );
    let fireball = Arc::new(DragonFireballEntity::new_shot(entity, &living.entity, aim));
    // Vanilla fires level event 1017 (dragon shoot) as the fireball is launched.
    if !living.entity.is_silent() {
        world.sync_world_event(
            WorldEvent::SoundDragonFireball,
            BlockPos::floored_v(dragon.pos()),
            0,
        );
    }
    world.spawn_entity(fireball);
}

/// Vanilla `StrafePlayerPhase.updatePath`.
fn update_path(dragon: &EnderDragonEntity) {
    let needs_path = dragon
        .phase_state()
        .path
        .as_ref()
        .is_none_or(super::super::DragonPath::is_finished);
    if needs_path {
        let from = dragon.nearest_node_index();
        let mut to = from as i32;
        {
            let mut state = dragon.phase_state();
            if rand::random_range(0..8) == 0 {
                state.strafe_clockwise = !state.strafe_clockwise;
                to += 6;
            }
            if state.strafe_clockwise {
                to += 1;
            } else {
                to -= 1;
            }
        }
        if dragon.crystals_alive() > 0 {
            to = to.rem_euclid(12);
        } else {
            to -= 12;
            to &= 7;
            to += 12;
        }
        let mut path = dragon.find_path(from, to as usize, None);
        if let Some(path) = path.as_mut() {
            path.next();
        }
        dragon.phase_state().path = path;
    }
    follow_path(&mut dragon.phase_state());
}

/// Vanilla `StrafePlayerPhase.setTarget`: pick the player and plan a path that
/// ends above them.
pub(super) fn set_target(dragon: &EnderDragonEntity, target: &Arc<Player>) {
    let target_pos = target.living_entity.entity.pos.load();
    let pos = dragon.pos();
    let from = dragon.nearest_node_index();
    let to = dragon.nearest_node_index_to(target_pos);
    let tx = target_pos.x.floor();
    let tz = target_pos.z.floor();
    let h = (target_pos.x - pos.x).hypot(target_pos.z - pos.z);
    let y_offset = (0.4 + h / 80.0 - 1.0).min(10.0);
    let ty = (target_pos.y + y_offset).floor();
    let final_node = DragonNode {
        x: tx,
        y: ty,
        z: tz,
    };

    let mut path = dragon.find_path(from, to, Some(final_node));
    if let Some(path) = path.as_mut() {
        path.next();
    }
    let mut state = dragon.phase_state();
    state.strafe_target = Some(target.gameprofile.id);
    state.path = path;
    follow_path(&mut state);
}
