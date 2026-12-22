use std::sync::{Arc, Weak, atomic::Ordering};

use crossbeam::atomic::AtomicCell;
use rand::RngExt;
use rocketmc_data::entity::EntityType;
use rocketmc_data::sound::Sound;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_util::math::{approach, degrees_difference_abs, wrap_degrees};

use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::control::{Control, MoveControlTrait};
use crate::entity::ai::goal::{Controls, Goal};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal},
    custom_sound::CustomSound,
    mob::{Mob, MobEntity},
};
use crate::plugin::api::events::entity::entity_target::TargetReason;

/// Vanilla `Phantom.TICKS_PER_FLAP`, `Mth.ceil(24.166098F)`.
const TICKS_PER_FLAP: i32 = 25;

const fn phantom_swoop_interval(extra_cycles: i32) -> i32 {
    (8 + extra_cycles) * 20
}

const fn phantom_should_begin_swoop(ticks_remaining: i32) -> bool {
    ticks_remaining <= 0
}

/// Vanilla `Phantom.AttackPhase`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AttackPhase {
    Circle,
    Swoop,
}

/// Vanilla `Phantom.TARGET`s: players, scanned for roughly every second.
const PHANTOM_HUNTS: &[Hunt] =
    &[Hunt::new(1, TargetMatch::Type(&EntityType::PLAYER), false).every(20)];

pub struct PhantomEntity {
    pub mob_entity: MobEntity,
    /// Vanilla `anchorPoint`: the spot the phantom circles around.
    anchor_point: AtomicCell<BlockPos>,
    /// Vanilla `moveTargetPoint`: where the move control currently flies to.
    move_target: AtomicCell<Vector3<f64>>,
    attack_phase: AtomicCell<AttackPhase>,
}

fn approach_degrees(current: f32, target: f32, step: f32) -> f32 {
    current + wrap_degrees(target - current).clamp(-step, step)
}

/// Vanilla `Phantom.PhantomMoveControl`: glides towards the move target with a speed that builds
/// up while flying straight.
struct PhantomMoveControl {
    speed: f32,
}

impl Control for PhantomMoveControl {}

impl MoveControlTrait for PhantomMoveControl {
    fn tick(&mut self, mob: &dyn Mob) {
        let Some(phantom) = mob.cast_any().downcast_ref::<PhantomEntity>() else {
            return;
        };
        let entity = phantom.get_entity();
        if entity.horizontal_collision.load(Ordering::Relaxed) {
            entity.yaw.store(entity.yaw.load() + 180.0);
            self.speed = 0.1;
        }

        let pos = entity.pos.load();
        let target = phantom.move_target.load();
        let mut dx = target.x - pos.x;
        let dy = target.y - pos.y;
        let mut dz = target.z - pos.z;
        let mut horizontal = dx.hypot(dz);
        if horizontal.abs() <= 1.0e-5 {
            return;
        }

        let scale = 1.0 - (dy * f64::from(0.7f32)).abs() / horizontal;
        dx *= scale;
        dz *= scale;
        horizontal = dx.hypot(dz);
        let distance = (dx * dx + dz * dz + dy * dy).sqrt();

        let old_yaw = entity.yaw.load();
        let wanted = dz.atan2(dx) as f32;
        let current = wrap_degrees(old_yaw + 90.0);
        let wanted_degrees = wrap_degrees(wanted.to_degrees());
        let new_yaw = approach_degrees(current, wanted_degrees, 4.0) - 90.0;
        entity.yaw.store(new_yaw);
        entity.body_yaw.store(new_yaw);

        if degrees_difference_abs(old_yaw, new_yaw) < 3.0 {
            self.speed = approach(self.speed, 1.8, 0.005 * (1.8 / self.speed));
        } else {
            self.speed = approach(self.speed, 0.2, 0.025);
        }

        let pitch = (-((-dy).atan2(horizontal)).to_degrees()) as f32;
        entity.pitch.store(pitch);

        let yaw_radians = f64::from((new_yaw + 90.0).to_radians());
        let speed = f64::from(self.speed);
        let wanted_velocity = Vector3::new(
            speed * yaw_radians.cos() * (dx / distance).abs(),
            speed * f64::from(pitch.to_radians()).sin() * (dy / distance).abs(),
            speed * yaw_radians.sin() * (dz / distance).abs(),
        );
        let velocity = entity.velocity.load();
        entity.velocity.store(Vector3::new(
            velocity.x + (wanted_velocity.x - velocity.x) * 0.2,
            velocity.y + (wanted_velocity.y - velocity.y) * 0.2,
            velocity.z + (wanted_velocity.z - velocity.z) * 0.2,
        ));
    }
}

fn as_phantom(mob: &dyn Mob) -> Option<&PhantomEntity> {
    mob.cast_any().downcast_ref::<PhantomEntity>()
}

/// Vanilla `PhantomAttackStrategyGoal`: circles above the target, then picks swoop moments.
struct PhantomAttackStrategyGoal {
    next_sweep_tick: i32,
}

impl PhantomAttackStrategyGoal {
    fn set_anchor_above_target(phantom: &PhantomEntity, mob: &dyn Mob) {
        let Some(target) = mob.get_mob_entity().get_target() else {
            return;
        };
        let above = 20 + mob.get_random().random_range(0..20);
        let target_pos = target.get_entity().block_pos.load();
        let world = phantom.get_entity().world.load();
        let y = (target_pos.0.y + above).max(world.sea_level + 1);
        phantom
            .anchor_point
            .store(BlockPos::new(target_pos.0.x, y, target_pos.0.z));
    }
}

impl Goal for PhantomAttackStrategyGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        mob.get_mob_entity()
            .get_target()
            .is_some_and(|target| target.get_entity().is_alive())
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.next_sweep_tick = 10;
        if let Some(phantom) = as_phantom(mob) {
            phantom.attack_phase.store(AttackPhase::Circle);
            Self::set_anchor_above_target(phantom, mob);
        }
    }

    fn stop(&mut self, mob: &dyn Mob) {
        let Some(phantom) = as_phantom(mob) else {
            return;
        };
        let anchor = phantom.anchor_point.load();
        let world = phantom.get_entity().world.load();
        let top = world.get_heightmap_height(
            rocketmc_world::chunk::ChunkHeightmapType::MotionBlocking,
            anchor.0.x,
            anchor.0.z,
        );
        let lift = 10 + mob.get_random().random_range(0..20);
        phantom
            .anchor_point
            .store(BlockPos::new(anchor.0.x, top + lift, anchor.0.z));
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(phantom) = as_phantom(mob) else {
            return;
        };
        if phantom.attack_phase.load() == AttackPhase::Circle {
            self.next_sweep_tick -= 1;
            if phantom_should_begin_swoop(self.next_sweep_tick) {
                phantom.attack_phase.store(AttackPhase::Swoop);
                Self::set_anchor_above_target(phantom, mob);
                self.next_sweep_tick = phantom_swoop_interval(mob.get_random().random_range(0..4));
                let entity = phantom.get_entity();
                entity.play_sound(Sound::EntityPhantomSwoop);
                if !entity.is_silent() {
                    entity.world.load().play_bedrock_level_sound(
                        "mob.phantom.swoop",
                        &entity.pos.load(),
                        0,
                    );
                }
            }
        }
    }

    fn controls(&self) -> Controls {
        Controls::empty()
    }
}

/// Vanilla `PhantomSweepAttackGoal`: dives at the target and bites it on contact.
struct PhantomSweepAttackGoal;

impl Goal for PhantomSweepAttackGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        mob.get_mob_entity().get_target().is_some()
            && as_phantom(mob)
                .is_some_and(|phantom| phantom.attack_phase.load() == AttackPhase::Swoop)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        if !target.get_entity().is_alive() {
            return false;
        }
        if target
            .get_player()
            .is_some_and(|player| player.is_spectator() || player.is_creative())
        {
            return false;
        }
        if !self.can_start(mob) {
            return false;
        }

        // Vanilla also makes the cats hiss; the phantom just gives up.
        let entity = mob.get_entity();
        if entity.tick_count.load(Ordering::Relaxed) % 20 == 0 {
            let area = entity.bounding_box.load().expand(16.0, 16.0, 16.0);
            let cat_near = entity
                .world
                .load()
                .get_entities_at_box(&area)
                .iter()
                .any(|other| {
                    other.get_entity().entity_type == &EntityType::CAT
                        && other.get_entity().is_alive()
                });
            if cat_near {
                return false;
            }
        }
        true
    }

    fn stop(&mut self, mob: &dyn Mob) {
        mob.set_mob_target(None, TargetReason::ForgotTarget);
        if let Some(phantom) = as_phantom(mob) {
            phantom.attack_phase.store(AttackPhase::Circle);
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(phantom) = as_phantom(mob) else {
            return;
        };
        let Some(target) = mob.get_mob_entity().get_target() else {
            return;
        };
        let target_entity = target.get_entity();
        let target_pos = target_entity.pos.load();
        phantom.move_target.store(Vector3::new(
            target_pos.x,
            target_pos.y + target_entity.get_eye_height() * 0.5,
            target_pos.z,
        ));

        let entity = phantom.get_entity();
        if entity
            .bounding_box
            .load()
            .expand(0.2, 0.2, 0.2)
            .intersects(&target_entity.bounding_box.load())
        {
            mob.get_mob_entity().living_entity.swing_hand();
            mob.do_hurt_target(target.as_ref());
            phantom.attack_phase.store(AttackPhase::Circle);
            if !entity.is_silent() {
                entity.play_sound(Sound::EntityPhantomBite);
                entity.world.load().play_bedrock_level_sound(
                    "mob.phantom.bite",
                    &entity.pos.load(),
                    0,
                );
            }
        } else if entity.horizontal_collision.load(Ordering::Relaxed)
            || phantom
                .mob_entity
                .living_entity
                .hurt_cooldown
                .load(Ordering::Relaxed)
                > 0
        {
            phantom.attack_phase.store(AttackPhase::Circle);
        }
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}

/// Vanilla `PhantomCircleAroundAnchorGoal`: orbits the anchor point at a drifting radius and height.
struct PhantomCircleAroundAnchorGoal {
    angle: f32,
    distance: f32,
    height: f32,
    clockwise: f32,
}

impl PhantomCircleAroundAnchorGoal {
    fn select_next(&mut self, phantom: &PhantomEntity) {
        let mut anchor = phantom.anchor_point.load();
        if anchor == BlockPos::new(0, 0, 0) {
            anchor = phantom.get_entity().block_pos.load();
            phantom.anchor_point.store(anchor);
        }
        self.angle += self.clockwise * 15.0 * (std::f32::consts::PI / 180.0);
        phantom.move_target.store(Vector3::new(
            f64::from(anchor.0.x) + f64::from(self.distance * self.angle.cos()),
            f64::from(anchor.0.y) + f64::from(-4.0 + self.height),
            f64::from(anchor.0.z) + f64::from(self.distance * self.angle.sin()),
        ));
    }
}

impl Default for PhantomCircleAroundAnchorGoal {
    fn default() -> Self {
        Self {
            angle: 0.0,
            distance: 5.0,
            height: 0.0,
            clockwise: 1.0,
        }
    }
}

impl Goal for PhantomCircleAroundAnchorGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        mob.get_mob_entity().get_target().is_none()
            || as_phantom(mob)
                .is_some_and(|phantom| phantom.attack_phase.load() == AttackPhase::Circle)
    }

    fn start(&mut self, mob: &dyn Mob) {
        let mut random = mob.get_random();
        self.distance = 5.0 + random.random::<f32>() * 10.0;
        self.height = -4.0 + random.random::<f32>() * 9.0;
        self.clockwise = if random.random::<bool>() { 1.0 } else { -1.0 };
        if let Some(phantom) = as_phantom(mob) {
            self.select_next(phantom);
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(phantom) = as_phantom(mob) else {
            return;
        };
        let mut random = mob.get_random();
        if random.random_range(0..350) == 0 {
            self.height = -4.0 + random.random::<f32>() * 9.0;
        }
        if random.random_range(0..250) == 0 {
            self.distance += 1.0;
            if self.distance > 15.0 {
                self.distance = 5.0;
                self.clockwise = -self.clockwise;
            }
        }
        if random.random_range(0..450) == 0 {
            self.angle = random.random::<f32>() * 2.0 * std::f32::consts::PI;
            self.select_next(phantom);
        }

        let entity = phantom.get_entity();
        let pos = entity.pos.load();
        let target = phantom.move_target.load();
        if target.squared_distance_to_vec(&pos) < 4.0 {
            self.select_next(phantom);
        }

        let world = entity.world.load();
        let block_pos = entity.block_pos.load();
        if target.y < pos.y && !world.get_block_state(&block_pos.down()).is_air() {
            self.height = self.height.max(1.0);
            self.select_next(phantom);
        }
        if target.y > pos.y && !world.get_block_state(&block_pos.up()).is_air() {
            self.height = -self.height.max(1.0);
            self.select_next(phantom);
        }
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}

impl PhantomEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let phantom = Self {
            mob_entity,
            anchor_point: AtomicCell::new(BlockPos::new(0, 0, 0)),
            move_target: AtomicCell::new(Vector3::new(0.0, 0.0, 0.0)),
            attack_phase: AtomicCell::new(AttackPhase::Circle),
        };
        let mob_arc = Arc::new(phantom);
        *mob_arc
            .mob_entity
            .move_control
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Box::new(PhantomMoveControl { speed: 0.1 });
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(
                1,
                Box::new(PhantomAttackStrategyGoal { next_sweep_tick: 0 }),
            );
            goal_selector.add_goal(2, Box::new(PhantomSweepAttackGoal));
            goal_selector.add_goal(3, Box::new(PhantomCircleAroundAnchorGoal::default()));
            hunting::apply(
                &mob_arc.mob_entity.target_selector,
                &mob_arc.mob_entity,
                PHANTOM_HUNTS,
            );
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(6, Box::new(RandomLookAroundGoal::default()));
        };

        mob_arc
    }
}

impl CustomSound for PhantomEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        Some(Sound::EntityPhantomHurt)
    }

    fn death_sound(&self) -> Option<Sound> {
        Some(Sound::EntityPhantomDeath)
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some("mob.phantom.hurt")
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some("mob.phantom.death")
    }
}

impl Mob for PhantomEntity {
    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(Sound::EntityPhantomAmbient)
    }

    fn play_ambient_sound(&self) {
        self.make_sound(Sound::EntityPhantomAmbient);
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity
                .world
                .load()
                .play_bedrock_level_sound("mob.phantom.idle", &entity.pos.load(), 0);
        }
    }

    fn burns_in_daylight(&self) -> bool {
        true
    }

    fn mob_on_flap(&self) {
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity.play_sound(Sound::EntityPhantomFlap);
            entity
                .world
                .load()
                .play_bedrock_level_sound("mob.phantom.flap", &entity.pos.load(), 0);
        }
    }

    fn mob_is_flapping(&self) -> bool {
        let entity = self.get_entity();
        // Vanilla `getUniqueFlapTickOffset` spreads the flaps by entity id.
        entity
            .entity_id
            .wrapping_mul(3)
            .wrapping_add(entity.tick_count.load(Ordering::Relaxed))
            % TICKS_PER_FLAP
            == 0
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn on_climbable(&self) -> bool {
        false
    }

    fn get_mob_gravity(&self) -> f64 {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::{TICKS_PER_FLAP, phantom_should_begin_swoop, phantom_swoop_interval};

    #[test]
    fn phantom_swoop_phase_switches_only_when_countdown_finishes() {
        assert!(!phantom_should_begin_swoop(1));
        assert!(phantom_should_begin_swoop(0));
        assert!(phantom_should_begin_swoop(-1));
        assert_eq!(phantom_swoop_interval(0), 160);
        assert_eq!(phantom_swoop_interval(3), 220);
    }

    #[test]
    fn phantom_flap_period_is_twenty_five_ticks() {
        assert_eq!(TICKS_PER_FLAP, 25);
    }
}
