//! Vanilla `Fox` inner goals.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Weak};

use rand::RngExt;
use rocketmc_data::Block;
use rocketmc_data::entity::EntityType;
use rocketmc_data::sound::Sound;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_util::math::{rot_lerp, signum};

use super::{FoxEntity, as_fox};
use crate::entity::EntityBase;
use crate::entity::ai::goal::melee_attack::MeleeAttackGoal;
use crate::entity::ai::goal::track_target::TrackTargetGoal;
use crate::entity::ai::goal::{Controls, Goal, GoalReach, to_goal_ticks};
use crate::entity::ai::pathfinder::NavigatorGoal;
use crate::entity::ai::target_predicate::TargetPredicate;
use crate::entity::mob::Mob;
use crate::entity::mob::neutral::find_by_uuid;
use crate::plugin::api::events::entity::entity_target::TargetReason;

type FoxCheck = fn(&FoxEntity) -> bool;

/// A shared goal with the checks and start step of vanilla's fox subclass.
pub struct FoxGoal<G> {
    inner: G,
    start_if: Option<FoxCheck>,
    continue_if: Option<FoxCheck>,
    on_start: Option<fn(&FoxEntity)>,
}

impl<G: Goal> FoxGoal<G> {
    pub const fn new(inner: G) -> Self {
        Self {
            inner,
            start_if: None,
            continue_if: None,
            on_start: None,
        }
    }

    /// Extra `canUse` check.
    pub const fn start_if(mut self, check: FoxCheck) -> Self {
        self.start_if = Some(check);
        self
    }

    /// Extra `canUse` and `canContinueToUse` check.
    pub const fn gated(mut self, check: FoxCheck) -> Self {
        self.start_if = Some(check);
        self.continue_if = Some(check);
        self
    }

    pub const fn on_start(mut self, step: fn(&FoxEntity)) -> Self {
        self.on_start = Some(step);
        self
    }

    fn passes(mob: &dyn Mob, check: Option<FoxCheck>) -> bool {
        check.is_none_or(|check| as_fox(mob).is_some_and(check))
    }
}

impl<G: Goal> Goal for FoxGoal<G> {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        Self::passes(mob, self.start_if) && self.inner.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        Self::passes(mob, self.continue_if) && self.inner.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        if let Some(step) = self.on_start
            && let Some(fox) = as_fox(mob)
        {
            step(fox);
        }
        self.inner.start(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.inner.stop(mob);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.inner.tick(mob);
    }

    fn should_run_every_tick(&self) -> bool {
        self.inner.should_run_every_tick()
    }

    fn can_stop(&self) -> bool {
        self.inner.can_stop()
    }

    fn controls(&self) -> Controls {
        self.inner.controls()
    }

    /// The fox checks only read the fox itself.
    fn tick_reach(&self, mob: &dyn Mob, running: bool) -> Option<GoalReach> {
        self.inner.tick_reach(mob, running)
    }
}

/// Vanilla `FoxMeleeAttackGoal`: bites without a swing, never from a sitting or crouched pose.
pub fn melee_attack(speed: f64) -> FoxGoal<MeleeAttackGoal> {
    FoxGoal::new(MeleeAttackGoal::new(speed, true).performing(bite))
        .start_if(|fox| {
            !fox.is_sitting() && !fox.is_sleeping() && !fox.is_crouching() && !fox.is_faceplanted()
        })
        .on_start(|fox| fox.set_interested(false))
}

fn bite(mob: &dyn Mob, target: &dyn EntityBase) {
    if mob.get_mob_entity().try_attack(mob.get_entity(), target) {
        mob.on_attack(target);
    }
    mob.get_entity().play_sound(Sound::EntityFoxBite);
}

fn look_at(mob: &dyn Mob, target: &Arc<dyn EntityBase>, max_yaw: f32, max_pitch: f32) {
    mob.get_mob_entity()
        .look_control
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .look_at_entity_with_range(target, max_yaw, max_pitch);
}

fn stop_navigation(mob: &dyn Mob) {
    mob.get_mob_entity().steered().navigator().stop();
}

fn living_target(mob: &dyn Mob) -> Option<Arc<dyn EntityBase>> {
    mob.get_mob_entity()
        .get_target()
        .filter(|target| target.get_entity().is_alive())
}

/// Vanilla `Fox.isPathClear`: room to leap at six points along the way.
fn is_path_clear(mob: &dyn Mob, target: &dyn EntityBase) -> bool {
    let entity = mob.get_entity();
    let fox = entity.pos.load();
    let target = target.get_entity().pos.load();
    let zdiff = target.z - fox.z;
    let xdiff = target.x - fox.x;
    let slope = zdiff / xdiff;
    let world = entity.world.load();
    (0..6u8).all(|i| {
        let step = f64::from(f32::from(i) / 6.0);
        let z = if slope == 0.0 { 0.0 } else { zdiff * step };
        let x = if slope == 0.0 {
            xdiff * step
        } else {
            z / slope
        };
        (1..4u8).all(|j| {
            let pos = BlockPos::floored(fox.x + x, fox.y + f64::from(j), fox.z + z);
            world.get_block_state(&pos).replaceable()
        })
    })
}

/// Vanilla `DefendTrustedTargetGoal`: attacks whatever last hurt the first trusted entity found.
pub struct DefendTrustedTargetGoal {
    track_target_goal: TrackTargetGoal,
    target_predicate: TargetPredicate,
    trusted: Option<Weak<dyn EntityBase>>,
    attacker: Option<Weak<dyn EntityBase>>,
    timestamp: i32,
}

impl DefendTrustedTargetGoal {
    #[must_use]
    pub fn new() -> Self {
        Self {
            track_target_goal: TrackTargetGoal::with_default(false),
            target_predicate: TargetPredicate::create_attackable(),
            trusted: None,
            attacker: None,
            timestamp: 0,
        }
    }

    /// Vanilla `TRUSTED_TARGET_SELECTOR` and the untrusted check.
    fn is_valid_attacker(fox: &FoxEntity, attacker: &dyn EntityBase) -> bool {
        attacker.get_living_entity().is_some_and(|living| {
            living.last_attacking_id.load(Relaxed) != 0
                && living.last_attack_time.load(Relaxed)
                    < living.entity.tick_count.load(Relaxed) + 600
        }) && !fox.trusts(attacker.get_entity().entity_uuid)
    }
}

impl Goal for DefendTrustedTargetGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if mob.get_random().random_range(0..to_goal_ticks(10)) != 0 {
            return false;
        }
        let Some(fox) = as_fox(mob) else {
            return false;
        };
        let world = mob.get_entity().world.load();
        let Some(trusted) = fox.trusted.load().into_iter().flatten().find_map(|uuid| {
            find_by_uuid(&world, uuid).filter(|entity| entity.get_living_entity().is_some())
        }) else {
            return false;
        };
        let Some(living) = trusted.get_living_entity() else {
            return false;
        };
        let timestamp = living.get_last_hurt_by_mob_timestamp();
        let attacker = living.get_last_hurt_by_mob();
        self.trusted = Some(Arc::downgrade(&trusted));
        self.attacker = attacker.as_ref().map(Arc::downgrade);
        if timestamp == self.timestamp {
            return false;
        }
        let Some(attacker) = attacker else {
            return false;
        };
        self.target_predicate.base_max_distance =
            self.track_target_goal.follow_range(mob.get_mob_entity());
        Self::is_valid_attacker(fox, attacker.as_ref())
            && self.track_target_goal.can_track(
                mob,
                Some(attacker.as_ref()),
                &self.target_predicate,
            )
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.track_target_goal.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.track_target_goal.start_targeting(
            mob,
            self.attacker.as_ref().and_then(Weak::upgrade),
            TargetReason::TargetAttackedOwner,
        );
        if let Some(trusted) = self.trusted.as_ref().and_then(Weak::upgrade)
            && let Some(living) = trusted.get_living_entity()
        {
            self.timestamp = living.get_last_hurt_by_mob_timestamp();
        }
        if let Some(fox) = as_fox(mob) {
            fox.get_entity().play_sound(Sound::EntityFoxAggro);
            fox.set_defending(true);
            fox.set_sleeping(false);
        }
        self.track_target_goal.start(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.trusted = None;
        self.attacker = None;
        self.track_target_goal.stop(mob);
    }

    fn controls(&self) -> Controls {
        self.track_target_goal.controls()
    }
}

/// Vanilla `FaceplantGoal`: stuck head first in snow for 40 ticks.
#[derive(Default)]
pub struct FaceplantGoal {
    countdown: i32,
}

impl Goal for FaceplantGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        as_fox(mob).is_some_and(FoxEntity::is_faceplanted)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.can_start(mob) && self.countdown > 0
    }

    fn start(&mut self, _mob: &dyn Mob) {
        self.countdown = self.get_tick_count(40);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        if let Some(fox) = as_fox(mob) {
            fox.set_faceplanted(false);
        }
    }

    fn tick(&mut self, _mob: &dyn Mob) {
        self.countdown -= 1;
    }

    fn controls(&self) -> Controls {
        Controls::LOOK | Controls::JUMP | Controls::MOVE
    }
}

/// Within this squared distance the fox stops and crouches.
const STALK_DISTANCE_SQ: f64 = 36.0;

/// Vanilla `StalkPreyGoal`: sneaks up on chickens and rabbits, then crouches to pounce.
#[derive(Default)]
pub struct StalkPreyGoal;

impl StalkPreyGoal {
    fn crouch(mob: &dyn Mob, fox: &FoxEntity) {
        fox.set_interested(true);
        fox.set_crouching(true);
        stop_navigation(mob);
    }
}

impl Goal for StalkPreyGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(fox) = as_fox(mob) else {
            return false;
        };
        if fox.is_sleeping() {
            return false;
        }
        let Some(target) = living_target(mob) else {
            return false;
        };
        let target_entity = target.get_entity();
        let prey = target_entity.entity_type == &EntityType::CHICKEN
            || target_entity.entity_type == &EntityType::RABBIT;
        prey && mob
            .get_entity()
            .pos
            .load()
            .squared_distance_to_vec(&target_entity.pos.load())
            > STALK_DISTANCE_SQ
            && !fox.is_crouching()
            && !fox.is_interested()
            && !mob.get_mob_entity().living_entity.jumping.load(Relaxed)
    }

    fn start(&mut self, mob: &dyn Mob) {
        if let Some(fox) = as_fox(mob) {
            fox.set_sitting(false);
            fox.set_faceplanted(false);
        }
    }

    fn stop(&mut self, mob: &dyn Mob) {
        let Some(fox) = as_fox(mob) else {
            return;
        };
        match mob.get_mob_entity().get_target() {
            Some(target) if is_path_clear(mob, target.as_ref()) => {
                Self::crouch(mob, fox);
                look_at(
                    mob,
                    &target,
                    mob.get_max_head_rotation(),
                    mob.get_max_look_pitch_change(),
                );
            }
            _ => {
                fox.set_interested(false);
                fox.set_crouching(false);
            }
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let (Some(fox), Some(target)) = (as_fox(mob), mob.get_mob_entity().get_target()) else {
            return;
        };
        look_at(
            mob,
            &target,
            mob.get_max_head_rotation(),
            mob.get_max_look_pitch_change(),
        );
        let pos = mob.get_entity().pos.load();
        let target_pos = target.get_entity().pos.load();
        if pos.squared_distance_to_vec(&target_pos) <= STALK_DISTANCE_SQ {
            Self::crouch(mob, fox);
        } else {
            mob.get_mob_entity()
                .steered()
                .navigator()
                .set_progress(NavigatorGoal::new(pos, target_pos, 1.5));
        }
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK
    }
}

/// Vanilla `FoxPounceGoal`: the leap from a full crouch, nose first into snow when it lands there.
#[derive(Default)]
pub struct PounceGoal;

impl PounceGoal {
    /// Pitch follows the leap's arc, then levels out once it is flat.
    fn tilt(mob: &dyn Mob) {
        let entity = mob.get_entity();
        let movement = entity.velocity.load();
        let pitch = entity.pitch.load();
        if movement.y * movement.y < f64::from(0.03f32) && pitch != 0.0 {
            entity.set_pitch(rot_lerp(0.2, pitch, 0.0));
            return;
        }
        let direction = movement.horizontal_length();
        let jumping = mob.get_mob_entity().living_entity.jumping.load(Relaxed);
        let upwards_bias = if jumping && movement.y > 0.0 {
            6.5
        } else {
            1.0
        };
        let biased_y = movement.y * upwards_bias;
        let len = direction.hypot(biased_y);
        if len > f64::from(1.0e-5f32) {
            let rotation = signum(-biased_y) * (direction / len).acos() * f64::from(180.0f32)
                / f64::from(std::f32::consts::PI);
            entity.set_pitch(rotation as f32);
        }
    }
}

impl Goal for PounceGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(fox) = as_fox(mob) else {
            return false;
        };
        if !fox.is_fully_crouched() {
            return false;
        }
        // Vanilla also compares the target's motion and facing direction, always equal for mobs.
        let Some(target) = living_target(mob) else {
            return false;
        };
        let clear = is_path_clear(mob, target.as_ref());
        if !clear {
            fox.set_crouching(false);
            fox.set_interested(false);
        }
        clear
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        let Some(fox) = as_fox(mob) else {
            return false;
        };
        if living_target(mob).is_none() {
            return false;
        }
        let entity = mob.get_entity();
        let dy = entity.velocity.load().y;
        let landed = dy * dy < f64::from(0.05f32)
            && entity.pitch.load().abs() < 15.0
            && entity.on_ground.load(Relaxed);
        !landed && !fox.is_faceplanted()
    }

    fn can_stop(&self) -> bool {
        false
    }

    fn start(&mut self, mob: &dyn Mob) {
        // Vanilla's `setJumping(true)` is reset by the jump control before it acts.
        if let Some(fox) = as_fox(mob) {
            fox.set_pouncing(true);
            fox.set_interested(false);
        }
        if let Some(target) = mob.get_mob_entity().get_target() {
            look_at(mob, &target, 60.0, 30.0);
            let entity = mob.get_entity();
            let offset = target.get_entity().pos.load() - entity.pos.load();
            let length = offset.length();
            let direction = if length < f64::from(1.0e-5f32) {
                Vector3::default()
            } else {
                offset / length
            };
            entity.set_velocity(
                entity.velocity.load() + Vector3::new(direction.x * 0.8, 0.9, direction.z * 0.8),
            );
        }
        stop_navigation(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        if let Some(fox) = as_fox(mob) {
            fox.set_crouching(false);
            fox.crouch_amount.store(0.0);
            fox.set_interested(false);
            fox.set_pouncing(false);
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(fox) = as_fox(mob) else {
            return;
        };
        let target = mob.get_mob_entity().get_target();
        if let Some(target) = &target {
            look_at(mob, target, 60.0, 30.0);
        }
        if !fox.is_faceplanted() {
            Self::tilt(mob);
        }

        let entity = mob.get_entity();
        if let Some(target) = target {
            let offset = entity.pos.load() - target.get_entity().pos.load();
            let (x, y, z) = (offset.x as f32, offset.y as f32, offset.z as f32);
            if (x * x + y * y + z * z).sqrt() <= 2.0 {
                if mob.get_mob_entity().try_attack(entity, target.as_ref()) {
                    mob.on_attack(target.as_ref());
                }
                return;
            }
        }
        let world = entity.world.load();
        if entity.pitch.load() > 0.0
            && entity.on_ground.load(Relaxed)
            && entity.velocity.load().y as f32 != 0.0
            && world.get_block(&entity.block_pos.load()).id == Block::SNOW.id
        {
            entity.set_pitch(60.0);
            mob.set_mob_target(None, TargetReason::Unknown);
            fox.set_faceplanted(true);
        }
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::JUMP
    }
}

/// Vanilla `Fox.FoxAlertableEntitiesSelector`: who keeps a fox from falling asleep.
fn is_alertable(fox: &FoxEntity, candidate: &dyn EntityBase) -> bool {
    let entity = candidate.get_entity();
    let kind = entity.entity_type;
    if kind == &EntityType::FOX {
        return false;
    }
    if kind == &EntityType::CHICKEN
        || kind == &EntityType::RABBIT
        || crate::entity::ai::target_match::is_enemy(kind)
    {
        return true;
    }
    if kind == &EntityType::WOLF || kind == &EntityType::CAT || kind == &EntityType::PARROT {
        return candidate.get_mob().is_some_and(|mob| !mob.is_tamed());
    }
    if let Some(player) = candidate.get_player()
        && (player.is_spectator() || player.is_creative())
    {
        return false;
    }
    if fox.trusts(entity.entity_uuid) {
        return false;
    }
    entity.pose.load() != rocketmc_data::entity::EntityPose::Sleeping && !entity.is_sneaking()
}

/// Vanilla `FoxBehaviorGoal.alertable`: something worth waking up for within 12 blocks.
fn is_alerted(fox: &FoxEntity) -> bool {
    let entity = fox.get_entity();
    let world = entity.world.load();
    let area = entity.bounding_box.load().expand(12.0, 6.0, 12.0);
    let pos = entity.pos.load();
    world.get_entities_at_box(&area).iter().any(|candidate| {
        let other = candidate.get_entity();
        candidate.get_living_entity().is_some()
            && other.entity_id != entity.entity_id
            && other.is_alive()
            && other.pos.load().squared_distance_to_vec(&pos) < 144.0
            && is_alertable(fox, candidate.as_ref())
    })
}

/// Vanilla `FoxBehaviorGoal.hasShelter`: out of the sky's view and not in a bright spot.
fn has_shelter(fox: &FoxEntity) -> bool {
    let entity = fox.get_entity();
    let pos = entity.pos.load();
    let eye = BlockPos::new(
        pos.x.floor() as i32,
        (pos.y + entity.get_eye_height()).floor() as i32,
        pos.z.floor() as i32,
    );
    !entity.world.load().can_see_sky(&eye) && fox.get_walk_target_value(&eye) >= 0.0
}

/// Vanilla `Fox.SleepGoal`: in daylight a sheltered, undisturbed fox curls up after a delay.
pub struct SleepGoal {
    countdown: i32,
}

impl Default for SleepGoal {
    fn default() -> Self {
        Self {
            countdown: rand::rng().random_range(0..140),
        }
    }
}

impl SleepGoal {
    fn can_sleep(&mut self, fox: &FoxEntity) -> bool {
        if self.countdown > 0 {
            self.countdown -= 1;
            return false;
        }
        fox.get_entity().world.load().is_bright_outside()
            && has_shelter(fox)
            && !is_alerted(fox)
            && !fox.get_entity().is_in_powder_snow.load(Relaxed)
    }
}

impl Goal for SleepGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(fox) = as_fox(mob) else {
            return false;
        };
        // Vanilla requires zero movement input; an idle navigator is the closest equivalent.
        if !mob.is_navigator_idle() {
            return false;
        }
        self.can_sleep(fox) || fox.is_sleeping()
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        as_fox(mob).is_some_and(|fox| self.can_sleep(fox))
    }

    fn start(&mut self, mob: &dyn Mob) {
        let Some(fox) = as_fox(mob) else {
            return;
        };
        fox.set_sitting(false);
        fox.set_crouching(false);
        fox.set_interested(false);
        fox.set_sleeping(true);
        mob.get_mob_entity().steered().navigator().stop();
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.countdown = rand::rng().random_range(0..140);
        if let Some(fox) = as_fox(mob) {
            fox.clear_states();
        }
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK | Controls::JUMP
    }
}

/// Vanilla `Fox.SeekShelterGoal`: flees thunder, and the sun when it is up and the fox can see the
/// sky, to a spot out of the sky's view. (Vanilla also skips villages, which is not checked here.)
pub struct SeekShelterGoal {
    flee: crate::entity::ai::goal::flee_sun::FleeSunGoal,
    interval: i32,
}

impl SeekShelterGoal {
    #[must_use]
    pub const fn new(speed: f64) -> Self {
        Self {
            flee: crate::entity::ai::goal::flee_sun::FleeSunGoal::new(speed),
            interval: to_goal_ticks(100),
        }
    }
}

impl Goal for SeekShelterGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(fox) = as_fox(mob) else {
            return false;
        };
        if fox.is_sleeping() || mob.get_mob_entity().get_target().is_some() {
            return false;
        }
        let world = mob.get_entity().world.load();
        let pos = mob.get_entity().block_pos.load();
        if world.is_thundering() && world.can_see_sky(&pos) {
            return self.flee.set_wanted_pos(mob);
        }
        if self.interval > 0 {
            self.interval -= 1;
            return false;
        }
        self.interval = 100;
        world.is_bright_outside() && world.can_see_sky(&pos) && self.flee.set_wanted_pos(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.flee.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        if let Some(fox) = as_fox(mob) {
            fox.clear_states();
        }
        self.flee.start(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.flee.stop(mob);
    }

    fn controls(&self) -> Controls {
        self.flee.controls()
    }
}

/// Ripe sweet berry bushes (age 2 and 3) and cave vines with glow berries.
struct EatBerriesTarget;

static EAT_BERRIES_TARGET: EatBerriesTarget = EatBerriesTarget;

impl crate::entity::ai::goal::move_to_target_pos::MoveToTargetPos for EatBerriesTarget {
    fn is_target_pos(&self, world: Arc<crate::world::World>, pos: BlockPos) -> bool {
        use rocketmc_data::block_properties::{
            CaveVinesLikeProperties, CaveVinesPlantLikeProperties, NetherWartLikeProperties,
        };

        let (block, state) = world.get_block_and_state(&pos);
        if block == &Block::SWEET_BERRY_BUSH {
            NetherWartLikeProperties::from_state_id(state.id).age >= 2
        } else if block == &Block::CAVE_VINES {
            CaveVinesLikeProperties::from_state_id(state.id).berries
        } else if block == &Block::CAVE_VINES_PLANT {
            CaveVinesPlantLikeProperties::from_state_id(state.id).berries
        } else {
            false
        }
    }

    /// Vanilla `FoxEatBerriesGoal.acceptedDistance`.
    fn get_desired_distance_to_target(&self) -> f64 {
        2.0
    }
}

/// Vanilla `Fox.FoxEatBerriesGoal`: walks to ripe berries, waits two seconds there and picks them.
pub struct EatBerriesGoal {
    base: crate::entity::ai::goal::move_to_target_pos::MoveToTargetPosGoal<EatBerriesTarget>,
    ticks_waited: i32,
}

impl EatBerriesGoal {
    #[must_use]
    pub fn new(speed: f64, range: i32, vertical_range: i32) -> Self {
        Self {
            base: crate::entity::ai::goal::move_to_target_pos::MoveToTargetPosGoal::new(
                crate::entity::ai::goal::ParentHandle::from_static(&EAT_BERRIES_TARGET),
                speed,
                range,
                vertical_range,
            ),
            ticks_waited: 0,
        }
    }

    /// Vanilla `onReachedTarget`: only while mob griefing is on.
    fn on_reached_target(&self, fox: &FoxEntity) {
        use rocketmc_data::block_properties::{
            CaveVinesLikeProperties, CaveVinesPlantLikeProperties, NetherWartLikeProperties,
        };
        use rocketmc_data::item::Item;
        use rocketmc_data::item_stack::ItemStack;
        use rocketmc_data::sound::SoundCategory;
        use rocketmc_world::world::BlockFlags;

        let entity = fox.get_entity();
        let world = entity.world.load_full();
        if !world.level_info.load().game_rules.mob_griefing {
            return;
        }
        let pos = self.base.get_target_pos();
        let (block, state) = world.get_block_and_state(&pos);
        let pitch = rand::rng().random_range(0.8f32..1.2f32);

        if block == &Block::SWEET_BERRY_BUSH {
            let mut props = NetherWartLikeProperties::from_state_id(state.id);
            let mut count = 1 + rand::rng().random_range(0..2) + i32::from(props.age == 3);
            let hand_empty = fox
                .mob_entity
                .living_entity
                .entity_equipment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&rocketmc_data::data_component_impl::EquipmentSlot::MAIN_HAND)
                .is_empty();
            if hand_empty {
                fox.mob_entity.set_item_slot(
                    &rocketmc_data::data_component_impl::EquipmentSlot::MAIN_HAND,
                    ItemStack::new(1, &Item::SWEET_BERRIES),
                );
                count -= 1;
            }
            if count > 0 {
                world.drop_stack(&pos, ItemStack::new(count as u8, &Item::SWEET_BERRIES));
            }
            world.play_sound_fine(
                Sound::BlockSweetBerryBushPickBerries,
                SoundCategory::Blocks,
                &pos.to_centered_f64(),
                1.0,
                pitch,
            );
            props.age = 1;
            world.set_block_state(&pos, props.to_state_id(block), BlockFlags::NOTIFY_LISTENERS);
        } else if block == &Block::CAVE_VINES || block == &Block::CAVE_VINES_PLANT {
            let new_state = if block == &Block::CAVE_VINES {
                let mut props = CaveVinesLikeProperties::from_state_id(state.id);
                props.berries = false;
                props.to_state_id(block)
            } else {
                let mut props = CaveVinesPlantLikeProperties::from_state_id(state.id);
                props.berries = false;
                props.to_state_id(block)
            };
            world.drop_stack(&pos, ItemStack::new(1, &Item::GLOW_BERRIES));
            world.play_sound_fine(
                Sound::BlockCaveVinesPickBerries,
                SoundCategory::Blocks,
                &pos.to_centered_f64(),
                1.0,
                pitch,
            );
            world.set_block_state(&pos, new_state, BlockFlags::NOTIFY_ALL);
        }
    }
}

impl Goal for EatBerriesGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        as_fox(mob).is_some_and(|fox| !fox.is_sleeping()) && self.base.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.base.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.ticks_waited = 0;
        if let Some(fox) = as_fox(mob) {
            fox.set_sitting(false);
        }
        self.base.start(mob);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        if self.base.is_reached_target() {
            if self.ticks_waited >= 40 {
                if let Some(fox) = as_fox(mob) {
                    self.on_reached_target(fox);
                }
            } else {
                self.ticks_waited += 1;
            }
        } else if rand::random::<f32>() < 0.05 {
            mob.get_entity().play_sound(Sound::EntityFoxSniff);
        }
        self.base.tick(mob);
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        self.base.controls()
    }
}

/// Loose items within 8 blocks that the fox may pick up right away.
fn nearby_loose_items(fox: &FoxEntity) -> Vec<Arc<dyn EntityBase>> {
    let entity = fox.get_entity();
    let area = entity.bounding_box.load().expand(8.0, 8.0, 8.0);
    entity
        .world
        .load()
        .get_entities_at_box(&area)
        .into_iter()
        .filter(|candidate| {
            candidate.get_entity().entity_type == &EntityType::ITEM
                && candidate.get_entity().is_alive()
                && candidate
                    .cast_any()
                    .downcast_ref::<crate::entity::item::ItemEntity>()
                    .is_some_and(|item| item.get_pickup_delay() == 0)
        })
        .collect()
}

fn walk_to_item(mob: &dyn Mob, item: &dyn EntityBase) {
    let mob_entity = mob.get_mob_entity();
    let from = mob_entity.living_entity.entity.pos.load();
    let to = item.get_entity().pos.load();
    mob_entity
        .steered()
        .navigator()
        .set_progress(NavigatorGoal::new(from, to, 1.2));
}

/// Vanilla `Fox.FoxSearchForItemsGoal`: an empty-mouthed fox walks to items lying nearby.
pub struct SearchForItemsGoal;

impl Goal for SearchForItemsGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(fox) = as_fox(mob) else {
            return false;
        };
        if !fox.held_item().is_empty() {
            return false;
        }
        if mob.get_mob_entity().get_target().is_some()
            || mob
                .get_mob_entity()
                .living_entity
                .get_last_hurt_by_mob()
                .is_some()
        {
            return false;
        }
        if rand::rng().random_range(0..10) != 0 {
            return false;
        }
        !nearby_loose_items(fox).is_empty()
    }

    fn start(&mut self, mob: &dyn Mob) {
        let Some(fox) = as_fox(mob) else {
            return;
        };
        if let Some(item) = nearby_loose_items(fox).first() {
            walk_to_item(mob, item.as_ref());
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(fox) = as_fox(mob) else {
            return;
        };
        if fox.held_item().is_empty()
            && mob.get_mob_entity().steered().navigator().is_idle()
            && let Some(item) = nearby_loose_items(fox).first()
        {
            walk_to_item(mob, item.as_ref());
        }
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}

/// Vanilla `Fox.PerchAndSearchGoal`: an idle fox sits and looks around a few times.
#[derive(Default)]
pub struct PerchAndSearchGoal {
    rel_x: f64,
    rel_z: f64,
    look_time: i32,
    looks_remaining: i32,
}

impl PerchAndSearchGoal {
    fn reset_look(&mut self) {
        let mut random = rand::rng();
        let angle = std::f64::consts::TAU * random.random::<f64>();
        self.rel_x = angle.cos();
        self.rel_z = angle.sin();
        self.look_time = to_goal_ticks(80 + random.random_range(0..20));
    }
}

impl Goal for PerchAndSearchGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(fox) = as_fox(mob) else {
            return false;
        };
        mob.get_mob_entity()
            .living_entity
            .get_last_hurt_by_mob()
            .is_none()
            && rand::random::<f32>() < 0.02
            && !fox.is_sleeping()
            && mob.get_mob_entity().get_target().is_none()
            && mob.is_navigator_idle()
            && !is_alerted(fox)
            && !fox.is_pouncing()
            && !fox.is_crouching()
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        self.looks_remaining > 0
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.reset_look();
        self.looks_remaining = 2 + rand::rng().random_range(0..3);
        if let Some(fox) = as_fox(mob) {
            fox.set_sitting(true);
        }
        mob.get_mob_entity().steered().navigator().stop();
    }

    fn stop(&mut self, mob: &dyn Mob) {
        if let Some(fox) = as_fox(mob) {
            fox.set_sitting(false);
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.look_time -= 1;
        if self.look_time <= 0 {
            self.looks_remaining -= 1;
            self.reset_look();
        }
        let entity = mob.get_entity();
        let pos = entity.pos.load();
        mob.get_mob_entity()
            .look_control
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .look_at(
                mob,
                pos.x + self.rel_x,
                entity.get_eye_y(),
                pos.z + self.rel_z,
            );
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK
    }
}
