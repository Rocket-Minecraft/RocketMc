use crate::entity::EntityBase;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_util::math::vector3::Vector3;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Weak};

use rand::RngExt;

use rocketmc_data::entity::EntityType;

use crate::entity::{
    Entity,
    ai::goal::{
        Controls, Goal, active_target::ActiveTargetGoal, look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal, ranged_attack::RangedAttackGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    ai::pathfinder::NavigatorGoal,
    mob::{Mob, MobEntity, RangedAttackMob},
    projectile::ThrownItemEntity,
    projectile::wind_charge::{WIND_CHARGE_GRAVITY, WindChargeEntity},
};

/// Vanilla: breezes take no fall damage at all.
const FALL_DAMAGE_IMMUNE: bool = true;

pub struct BreezeEntity {
    pub mob_entity: MobEntity,
}

impl BreezeEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let breeze = Self { mob_entity };
        let mob_arc = Arc::new(breeze);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            // Vanilla `LongJump`: the breeze leaps toward its target when it
            // fights, up to ~15 blocks horizontally / 5 vertically.
            goal_selector.add_goal(
                2,
                Box::new(BreezeJumpGoal::new(Arc::new(AtomicI64::new(0)))),
            );
            // Vanilla Breeze Slide: reposition on the ground around its target
            // instead of remaining stationary between long jumps.
            goal_selector.add_goal(
                3,
                Box::new(BreezeSlideGoal::new(Arc::new(AtomicI64::new(0)))),
            );
            // Vanilla `BreezeAttack`: shoot wind charges at the target, with a
            // few seconds between volleys.
            let ranged: Arc<dyn RangedAttackMob> = mob_arc.clone();
            goal_selector.add_goal(
                2,
                Box::new(RangedAttackGoal::new(
                    Arc::downgrade(&ranged),
                    1.0,
                    60,
                    20.0,
                )),
            );
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(
                1,
                ActiveTargetGoal::with_default(&mob_arc.mob_entity, &EntityType::PLAYER, true),
            );
        };

        mob_arc
    }
}

impl Mob for BreezeEntity {
    /// Vanilla `Breeze.getAmbientSound`: different idle sounds on the ground and in the air.
    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(if self.get_entity().on_ground.load(Ordering::Relaxed) {
            Sound::EntityBreezeIdleGround
        } else {
            Sound::EntityBreezeIdleAir
        })
    }

    fn cause_fall_damage(
        &self,
        caller: &dyn EntityBase,
        fall_distance: f32,
        _damage_modifier: f32,
    ) -> bool {
        // The land sound still plays, but vanilla breezes never take fall
        // damage from their constant hopping.
        if fall_distance > 3.0 {
            caller.play_entity_sound(Sound::EntityBreezeLand, 1.0, 1.0);
        }
        !FALL_DAMAGE_IMMUNE
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }
}

/// Vanilla breeze `LongJump`: windup for five ticks, then launch toward the
/// target. Horizontal speed is capped at 1.4 blocks/tick and the jump can
/// clear up to five blocks vertically.
struct BreezeJumpGoal {
    next_jump_age: Arc<AtomicI64>,
    prepare_ticks: i32,
    launch_velocity: Option<Vector3<f64>>,
    launched: bool,
}

impl BreezeJumpGoal {
    const fn new(next_jump_age: Arc<AtomicI64>) -> Self {
        Self {
            next_jump_age,
            prepare_ticks: 0,
            launch_velocity: None,
            launched: false,
        }
    }
}

impl Goal for BreezeJumpGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let entity = &mob.get_mob_entity().living_entity.entity;
        if !entity.on_ground.load(Ordering::Relaxed)
            || entity.world.load().get_world_age() < self.next_jump_age.load(Ordering::Relaxed)
        {
            return false;
        }
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        let mob_pos = entity.pos.load();
        let target_pos = target.get_entity().pos.load();
        let dx = target_pos.x - mob_pos.x;
        let dz = target_pos.z - mob_pos.z;
        let horizontal_sq = dx * dx + dz * dz;
        (16.0..=400.0).contains(&horizontal_sq) && (target_pos.y - mob_pos.y).abs() <= 5.0
    }

    fn start(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        let Some(target) = mob.get_mob_entity().get_target() else {
            return;
        };
        let from = entity.pos.load();
        let to = target.get_entity().pos.load();
        let dx = to.x - from.x;
        let dz = to.z - from.z;
        let distance = dx.hypot(dz).max(0.001);
        let horizontal_speed = (distance / 12.0).clamp(0.65, 1.4);
        self.launch_velocity = Some(Vector3::new(
            dx / distance * horizontal_speed,
            if to.y > from.y { 0.9 } else { 0.75 },
            dz / distance * horizontal_speed,
        ));
        self.prepare_ticks = 5;
        self.launched = false;
    }

    fn tick(&mut self, mob: &dyn Mob) {
        if self.prepare_ticks <= 0 {
            return;
        }
        self.prepare_ticks -= 1;
        if self.prepare_ticks == 0
            && let Some(velocity) = self.launch_velocity.take()
        {
            let entity = &mob.get_mob_entity().living_entity.entity;
            entity.set_velocity(velocity);
            entity.world.load().play_sound(
                Sound::EntityBreezeJump,
                SoundCategory::Hostile,
                &entity.pos.load(),
            );
            self.launched = true;
        }
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.prepare_ticks > 0
            || !mob
                .get_mob_entity()
                .living_entity
                .entity
                .on_ground
                .load(Ordering::Relaxed)
    }

    fn stop(&mut self, mob: &dyn Mob) {
        if self.launched {
            self.next_jump_age.store(
                mob.get_entity().world.load().get_world_age() + 32,
                Ordering::Relaxed,
            );
        }
        self.prepare_ticks = 0;
        self.launch_velocity = None;
        self.launched = false;
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::JUMP
    }
}

/// Ground slide goal: while a target is within 24 blocks, move to a random
/// point 4–8 blocks from it. This reproduces the Breeze's distinctive circling
/// and sliding movement without teleporting or bypassing normal pathfinding.
struct BreezeSlideGoal {
    next_slide_age: Arc<AtomicI64>,
    destination: Option<Vector3<f64>>,
}

impl BreezeSlideGoal {
    const fn new(next_slide_age: Arc<AtomicI64>) -> Self {
        Self {
            next_slide_age,
            destination: None,
        }
    }
}

impl Goal for BreezeSlideGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let entity = &mob.get_mob_entity().living_entity.entity;
        if !entity.on_ground.load(Ordering::Relaxed)
            || entity.world.load().get_world_age() < self.next_slide_age.load(Ordering::Relaxed)
            || entity.has_passengers()
        {
            return false;
        }
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        let from = entity.pos.load();
        let target_pos = target.get_entity().pos.load();
        let distance_sq = from.squared_distance_to_vec(&target_pos);
        if !(16.0..=576.0).contains(&distance_sq) {
            return false;
        }
        let angle = mob.get_random().random_range(0.0..std::f64::consts::TAU);
        let radius = mob.get_random().random_range(4.0..=8.0);
        self.destination = Some(Vector3::new(
            target_pos.x + angle.cos() * radius,
            from.y,
            target_pos.z + angle.sin() * radius,
        ));
        true
    }

    fn start(&mut self, mob: &dyn Mob) {
        if let Some(destination) = self.destination {
            let current = mob.get_mob_entity().living_entity.entity.pos.load();
            mob.get_mob_entity()
                .steered()
                .navigator()
                .set_progress(NavigatorGoal::new(current, destination, 1.2));
        }
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        !mob.is_navigator_idle() && !mob.get_entity().has_passengers()
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.destination = None;
        mob.get_mob_entity().steered().navigator().stop();
        self.next_slide_age.store(
            mob.get_entity().world.load().get_world_age() + 20,
            Ordering::Relaxed,
        );
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}

impl RangedAttackMob for BreezeEntity {
    /// Vanilla `Breeze` wind-charge shot: a breeze wind charge from eye
    /// height, aimed straight at the target with the same speed a player
    /// throw uses.
    fn perform_ranged_attack(&self, target: &Arc<dyn EntityBase>, _power: f32) {
        let entity = self.get_entity();
        let world = entity.world.load_full();

        let spawn_pos = entity.pos.load()
            + Vector3::new(
                0.0,
                f64::from(entity.entity_dimension.load().eye_height) - 0.1,
                0.0,
            );
        let wind_entity = Entity::new(world.clone(), spawn_pos, &EntityType::BREEZE_WIND_CHARGE);
        let thrown = ThrownItemEntity::new(wind_entity, entity, WIND_CHARGE_GRAVITY);
        thrown.entity.pos.store(spawn_pos);

        let target_entity = target.get_entity();
        let target_pos = target_entity.pos.load();
        let dx = target_pos.x - spawn_pos.x;
        let dy = (target_pos.y + f64::from(target_entity.entity_dimension.load().height) / 3.0)
            - spawn_pos.y;
        let dz = target_pos.z - spawn_pos.z;
        thrown.set_velocity(dx, dy, dz, 1.5, 1.0);

        if !entity.silent.load(std::sync::atomic::Ordering::Relaxed) {
            world.play_sound(
                Sound::EntityBreezeShoot,
                SoundCategory::Hostile,
                &entity.pos.load(),
            );
        }

        let charge: Arc<dyn EntityBase> = Arc::new(WindChargeEntity::new_breeze(thrown));
        world.spawn_entity(charge);
    }
}
