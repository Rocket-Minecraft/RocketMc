use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering},
};

use uuid::Uuid;

use rocketmc_data::BlockState;
use rocketmc_data::game_event::GameEvent;
use rocketmc_data::particle::Particle;
use rocketmc_data::{
    damage::DamageType,
    effect::StatusEffect,
    entity::{EntityPose, EntityStatus, EntityType},
    potion::Effect,
    sound::{Sound, SoundCategory},
};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::bedrock::client::set_actor_data::{
    MetadataValue, SyncedActorDataList, entity_data_flag, entity_data_key,
};
use rocketmc_protocol::bedrock::server::actor_event::ActorEventID;
use rocketmc_util::GameMode;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        Controls, Goal, GoalReach, look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal, melee_attack::MeleeAttackGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    mob::{
        Mob, MobEntity,
        warden_anger::{ANGER_HOSTILE_THRESHOLD, WardenAngerManager, fire_anger_change},
    },
    projectile,
};
use crate::plugin::api::events::entity::entity_target::TargetReason;
use crate::world::World;
use crate::world::game_event::{GameEventContext, GameEventListener};

const EMERGE_DURATION: i32 = 134;
const DARKNESS_DISPLAY_LIMIT: i32 = 200;
const DARKNESS_DURATION: i32 = 260;
/// Vanilla: the darkness pulse repeats every 6 seconds, 20-block ovoid,
/// whether the warden is angered or not.
const DARKNESS_PULSE_INTERVAL: i32 = 120;
const DARKNESS_RADIUS: f64 = 20.0;
/// Vanilla digging animation before the warden despawns.
const DIG_DURATION: i32 = 100;
/// Vanilla: the warden digs down after 60 seconds of detecting nothing.
const DIG_CALM_TICKS: i32 = 1200;
/// Vanilla sniff: 4.2 s, then 5-10 s until the next sniff.
const SNIFF_DURATION: i32 = 84;
const SNIFF_COOLDOWN_MIN: i64 = 100;
const SNIFF_COOLDOWN_MAX: i64 = 200;
/// Vanilla roar: 4.2 s.
const ROAR_DURATION: i32 = 84;
/// Vanilla sonic boom: 1.7 s charge (34 ticks), 1.3 s recovery.
const SONIC_BOOM_CHARGE: i32 = 34;
const SONIC_BOOM_RECOVERY_TICKS: i64 = 26;
const SONIC_BOOM_RANGE_HORIZONTAL: f64 = 14.0;
const SONIC_BOOM_RANGE_VERTICAL: f64 = 20.0;
/// Beyond melee reach — the melee goal owns closer targets.
const SONIC_BOOM_MIN_HORIZONTAL: f64 = 3.0;
/// The warden's own vibration listener radius (calibrated-sensor sized).
const VIBRATION_LISTENER_RANGE: i32 = 16;
/// Vanilla: after a sniff, the nearest mob within 6 h / 20 v gains 35 anger.
const SNIFF_ANGER_RANGE_H: f64 = 6.0;
const SNIFF_ANGER_RANGE_V: f64 = 20.0;

fn sonic_boom_particle_positions(start: Vector3<f64>, end: Vector3<f64>) -> Vec<Vector3<f64>> {
    let delta = end - start;
    let distance = delta.length();
    if distance <= f64::EPSILON {
        return Vec::new();
    }
    let direction = delta.normalize();
    let mut positions = Vec::new();
    let mut travelled = 1.0;
    while travelled <= distance {
        positions.push(start + direction * travelled);
        travelled += 1.0;
    }
    positions
}

pub struct WardenEntity {
    pub mob_entity: MobEntity,
    emerge_ticks: Arc<AtomicI32>,
    anger: Arc<WardenAngerManager>,
    sniff_ticks: Arc<AtomicI32>,
    roar_ticks: Arc<AtomicI32>,
    pending_roar: Arc<AtomicBool>,
    dig_ticks: Arc<AtomicI32>,
    calm_ticks: Arc<AtomicI32>,
    sonic_charge_ticks: Arc<AtomicI32>,
    darkness_pulse: Arc<AtomicI32>,
    /// Bedrock-only: whether the heartbeat actor-data key is currently on.
    heartbeat_active: Arc<AtomicBool>,
}

// ── Goals ────────────────────────────────────────────────────────────────────

struct EmergeGoal {
    emerge_ticks: Arc<AtomicI32>,
}

impl Goal for EmergeGoal {
    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        self.emerge_ticks.load(Ordering::Relaxed) > 0
    }

    fn start(&mut self, mob: &dyn Mob) {
        mob.get_mob_entity().steered().navigator().stop();
    }

    fn stop(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        if entity.pose.load() == EntityPose::Emerging {
            entity.set_pose(EntityPose::Standing);
        }
        entity.set_bedrock_flag(entity_data_flag::EMERGING, false);
    }

    fn tick(&mut self, _mob: &dyn Mob) {
        self.emerge_ticks.fetch_sub(1, Ordering::Relaxed);
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn can_stop(&self) -> bool {
        false
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK | Controls::JUMP | Controls::TARGET
    }
}

/// Vanilla `Roar`: plays on first reaching the hostility threshold, 4.2 s,
/// then adds the one-time +20 hostility bonus to the roar target.
struct RoarGoal {
    roar_ticks: Arc<AtomicI32>,
    roar_target: Arc<Mutex<Option<Uuid>>>,
    anger: Arc<WardenAngerManager>,
}

impl Goal for RoarGoal {
    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        self.roar_ticks.load(Ordering::Relaxed) > 0
    }

    fn start(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        let world = entity.world.load();
        mob.get_mob_entity().steered().navigator().stop();
        entity.set_pose(EntityPose::Roaring);
        entity.set_bedrock_flag(entity_data_flag::ROARING, true);
        world.play_sound_fine(
            Sound::EntityWardenRoar,
            SoundCategory::Hostile,
            &entity.pos.load(),
            3.0,
            1.0,
        );
    }

    fn stop(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        if entity.pose.load() == EntityPose::Roaring {
            entity.set_pose(EntityPose::Standing);
        }
        entity.set_bedrock_flag(entity_data_flag::ROARING, false);
        if let Some(target) = self
            .roar_target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let world = entity.world.load();
            let old = self.anger.get_anger(&target);
            let new = self.anger.on_reached_hostility(target);
            fire_anger_change(&world, entity.entity_id, target, old, new);
        }
    }

    fn tick(&mut self, _mob: &dyn Mob) {
        self.roar_ticks.fetch_sub(1, Ordering::Relaxed);
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn can_stop(&self) -> bool {
        false
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK | Controls::JUMP | Controls::TARGET
    }
}

/// Vanilla `Dig`: after 60 s of detecting nothing the warden burrows down and
/// despawns (named wardens never do). Invulnerable during the animation.
const fn warden_can_dig(persistence_required: bool, has_custom_name: bool) -> bool {
    !persistence_required && !has_custom_name
}

struct DigGoal {
    dig_ticks: Arc<AtomicI32>,
}

impl Goal for DigGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        warden_can_dig(
            mob_entity.persistence_required.load(Ordering::Relaxed),
            entity.custom_name.load().is_some(),
        ) && self.dig_ticks.load(Ordering::Relaxed) > 0
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.can_start(mob)
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.dig_ticks.store(0, Ordering::Relaxed);
        let entity = &mob.get_mob_entity().living_entity.entity;
        if entity.pose.load() == EntityPose::Digging {
            entity.set_pose(EntityPose::Standing);
        }
        entity.set_bedrock_flag(entity_data_flag::DIGGING, false);
    }

    fn start(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        let world = entity.world.load();
        mob.get_mob_entity().steered().navigator().stop();
        entity.set_pose(EntityPose::Digging);
        entity.set_bedrock_flag(entity_data_flag::DIGGING, true);
        world.play_sound_fine(
            Sound::EntityWardenDig,
            SoundCategory::Hostile,
            &entity.pos.load(),
            5.0,
            1.0,
        );
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let remaining = self.dig_ticks.fetch_sub(1, Ordering::Relaxed);
        if remaining == 1 {
            let entity = &mob.get_mob_entity().living_entity.entity;
            let world = entity.world.load();
            world.play_sound_fine(
                Sound::EntityWardenDig,
                SoundCategory::Hostile,
                &entity.pos.load(),
                5.0,
                1.0,
            );
            entity.remove();
        }
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn can_stop(&self) -> bool {
        false
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK | Controls::JUMP | Controls::TARGET
    }
}

/// Vanilla `Sniff`: idle sniffing; when it finishes, the nearest mob within
/// 6 blocks horizontally / 20 vertically gains 35 anger.
struct SniffGoal {
    sniff_ticks: Arc<AtomicI32>,
    next_sniff_age: Arc<AtomicI64>,
    anger: Arc<WardenAngerManager>,
}

impl Goal for SniffGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if self.sniff_ticks.load(Ordering::Relaxed) > 0
            || self.next_sniff_age.load(Ordering::Relaxed)
                > mob
                    .get_mob_entity()
                    .living_entity
                    .entity
                    .world
                    .load()
                    .get_world_age()
        {
            return false;
        }
        let entity = &mob.get_mob_entity().living_entity.entity;
        if entity.pose.load() != EntityPose::Standing || !entity.on_ground.load(Ordering::Relaxed) {
            return false;
        }
        // Only when the warden has nothing to chase and nothing pending.
        mob.get_mob_entity().get_target().is_none()
            && !self.anger.is_agitated()
            && self.anger.top_anger().is_none()
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        self.sniff_ticks.load(Ordering::Relaxed) > 0
    }

    fn start(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        let world = entity.world.load();
        entity.set_pose(EntityPose::Sniffing);
        entity.set_bedrock_flag(entity_data_flag::SNIFFING, true);
        self.sniff_ticks.store(SNIFF_DURATION, Ordering::Relaxed);
        world.play_sound_fine(
            Sound::EntityWardenSniff,
            SoundCategory::Hostile,
            &entity.pos.load(),
            3.0,
            1.0,
        );
    }

    fn stop(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        if entity.pose.load() == EntityPose::Sniffing {
            entity.set_pose(EntityPose::Standing);
        }
        entity.set_bedrock_flag(entity_data_flag::SNIFFING, false);
        let world = entity.world.load();
        self.next_sniff_age.store(
            world.get_world_age() + rand::random_range(SNIFF_COOLDOWN_MIN..=SNIFF_COOLDOWN_MAX),
            Ordering::Relaxed,
        );
        // +35 anger to the nearest living mob within the sniff cone.
        let pos = entity.pos.load();
        let search_radius = SNIFF_ANGER_RANGE_V.max(SNIFF_ANGER_RANGE_H);
        let mut candidates: Vec<_> = world
            .get_nearby_entities(pos, search_radius)
            .into_iter()
            .collect();
        candidates.extend(
            world
                .get_nearby_players(pos, search_radius)
                .into_iter()
                .map(|player| {
                    let uuid = player.get_entity().entity_uuid;
                    (uuid, player as Arc<dyn EntityBase>)
                }),
        );

        let mut nearest: Option<(Arc<dyn EntityBase>, f64)> = None;
        for (uuid, candidate) in candidates {
            if uuid == entity.entity_uuid || candidate.get_living_entity().is_none() {
                continue;
            }
            let candidate_pos = candidate.get_entity().pos.load();
            let dxz = (candidate_pos.x - pos.x).hypot(candidate_pos.z - pos.z);
            if dxz > SNIFF_ANGER_RANGE_H || (candidate_pos.y - pos.y).abs() > SNIFF_ANGER_RANGE_V {
                continue;
            }
            let dist = dxz;
            if nearest.as_ref().is_none_or(|(_, best)| dist < *best) {
                nearest = Some((candidate, dist));
            }
        }
        if let Some((nearest, _)) = nearest {
            let offender = nearest.get_entity().entity_uuid;
            let old = self.anger.get_anger(&offender);
            let new = self.anger.increase_anger_at_sniff(offender).1;
            fire_anger_change(&world, entity.entity_id, offender, old, new);
            world.send_entity_status(entity, EntityStatus::TendrilsShiver, ActorEventID::None);
        }
    }

    fn tick(&mut self, _mob: &dyn Mob) {
        self.sniff_ticks.fetch_sub(1, Ordering::Relaxed);
    }

    fn tick_reach(&self, _mob: &dyn Mob, _running: bool) -> Option<GoalReach> {
        Some(GoalReach {
            entities: SNIFF_ANGER_RANGE_V.max(SNIFF_ANGER_RANGE_H),
            players: SNIFF_ANGER_RANGE_V.max(SNIFF_ANGER_RANGE_H),
            ..GoalReach::default()
        })
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn can_stop(&self) -> bool {
        false
    }

    fn controls(&self) -> Controls {
        Controls::empty()
    }
}

/// Vanilla `SonicBoom`: 34-tick charge, 10 damage, then 26-tick recovery.
struct SonicBoomGoal {
    sonic_charge_ticks: Arc<AtomicI32>,
    last_boom_age: Arc<AtomicI64>,
}

impl SonicBoomGoal {
    fn busy(&self) -> bool {
        self.sonic_charge_ticks.load(Ordering::Relaxed) > 0
    }
}

impl Goal for SonicBoomGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if self.busy() {
            return false;
        }
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        if entity.pose.load() != EntityPose::Standing {
            return false;
        }
        let world = entity.world.load();
        let age = world.get_world_age();
        if age - self.last_boom_age.load(Ordering::Relaxed) < SONIC_BOOM_RECOVERY_TICKS {
            return false;
        }
        let Some(target) = mob_entity.get_target() else {
            return false;
        };
        if target
            .get_living_entity()
            .is_none_or(|living| living.dead.load(Ordering::Relaxed))
        {
            return false;
        }
        let pos = entity.pos.load();
        let target_pos = target.get_entity().pos.load();
        let horizontal = (target_pos.x - pos.x).hypot(target_pos.z - pos.z);
        horizontal > SONIC_BOOM_MIN_HORIZONTAL
            && horizontal <= SONIC_BOOM_RANGE_HORIZONTAL
            && (target_pos.y - pos.y).abs() <= SONIC_BOOM_RANGE_VERTICAL
    }

    fn start(&mut self, mob: &dyn Mob) {
        let mob_entity = mob.get_mob_entity();
        mob_entity.steered().navigator().stop();
        mob_entity
            .living_entity
            .entity
            .set_bedrock_flag(entity_data_flag::CHARGING, true);
        self.sonic_charge_ticks
            .store(SONIC_BOOM_CHARGE, Ordering::Relaxed);
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        self.busy()
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let remaining = self.sonic_charge_ticks.fetch_sub(1, Ordering::Relaxed);
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        let world = entity.world.load();
        if remaining == SONIC_BOOM_CHARGE - 10 {
            // Vanilla broadcasts the sonic-charge entity event at 0.5 s.
            world.send_entity_status(entity, EntityStatus::SonicCharge, ActorEventID::None);
            world.play_sound_fine(
                Sound::EntityWardenSonicCharge,
                SoundCategory::Hostile,
                &entity.pos.load(),
                3.0,
                1.0,
            );
            return;
        }
        if remaining != 1 {
            return;
        }
        // Fire the boom.
        let age = world.get_world_age();
        self.last_boom_age.store(age, Ordering::Relaxed);
        entity.set_bedrock_flag(entity_data_flag::CHARGING, false);
        entity.set_pose(EntityPose::Shooting);
        entity.set_bedrock_flag(entity_data_flag::SONIC_BOOM, true);
        world.play_sound_fine(
            Sound::EntityWardenSonicBoom,
            SoundCategory::Hostile,
            &entity.pos.load(),
            3.0,
            1.0,
        );
        let eye = entity.get_eye_pos();
        let Some(target) = mob_entity.get_target() else {
            return;
        };
        let target_entity = target.get_entity();
        let target_eye = target_entity.get_eye_pos();
        let delta = target_eye - eye;
        let horizontal = delta.x.hypot(delta.z);
        if horizontal > SONIC_BOOM_RANGE_HORIZONTAL || delta.y.abs() > SONIC_BOOM_RANGE_VERTICAL {
            return;
        }
        for particle_pos in sonic_boom_particle_positions(eye, target_eye) {
            world.spawn_particle(
                particle_pos,
                Vector3::new(0.0, 0.0, 0.0),
                1.0,
                1,
                Particle::SonicBoom,
            );
        }
        let caller: &dyn EntityBase = mob;
        target.damage_with_context(
            caller,
            10.0,
            DamageType::SONIC_BOOM,
            Some(eye),
            Some(caller),
            Some(caller),
        );
    }

    fn tick_reach(&self, mob: &dyn Mob, _running: bool) -> Option<GoalReach> {
        // The target can be arbitrarily far away from the Warden's current
        // island when a charge starts or while it is in progress. Retain the
        // exact target link instead of relying on a spatial radius.
        let links = mob
            .get_mob_entity()
            .get_target()
            .map(|target| target.get_entity().entity_id)
            .into_iter()
            .collect();
        Some(GoalReach {
            links,
            ..GoalReach::default()
        })
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.sonic_charge_ticks.store(0, Ordering::Relaxed);
        let entity = &mob.get_mob_entity().living_entity.entity;
        entity.set_bedrock_flag(entity_data_flag::CHARGING, false);
        entity.set_bedrock_flag(entity_data_flag::SONIC_BOOM, false);
        if entity.pose.load() == EntityPose::Shooting {
            entity.set_pose(EntityPose::Standing);
        }
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn can_stop(&self) -> bool {
        false
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK
    }
}

/// Vanilla `SetWardenTarget`: the attack target is the entity with the
/// highest anger level at or above the hostility threshold.
struct AngerTargetGoal {
    anger: Arc<WardenAngerManager>,
    pending_roar: Arc<AtomicBool>,
    roar_target: Arc<Mutex<Option<Uuid>>>,
    last_hostile: Arc<Mutex<Option<Uuid>>>,
    search_cooldown: i32,
}

impl AngerTargetGoal {
    fn resolve_target(&self, mob: &dyn Mob) -> Option<(Arc<dyn EntityBase>, Uuid, bool)> {
        let (offender, level) = self.anger.top_anger()?;
        let entity = &mob.get_mob_entity().living_entity.entity;
        let world = entity.world.load();
        let target = world.get_entity_by_uuid(offender).or_else(|| {
            world
                .get_player_by_uuid(offender)
                .map(|player| player as Arc<dyn EntityBase>)
        });
        let Some(target) = target else {
            // Target is gone (died, changed world) — vanilla clears the anger.
            self.anger.clear_anger_at(&offender);
            return None;
        };
        if target
            .get_living_entity()
            .is_none_or(|living| living.dead.load(Ordering::Relaxed))
        {
            self.anger.clear_anger_at(&offender);
            return None;
        }
        // Creative / spectator offenders are dropped, like vanilla.
        if mob.as_valid_target(Some(target.clone())).is_none() {
            self.anger.clear_anger_at(&offender);
            return None;
        }
        Some((target, offender, level >= ANGER_HOSTILE_THRESHOLD))
    }
}

impl Goal for AngerTargetGoal {
    fn tick_reach(&self, mob: &dyn Mob, _running: bool) -> Option<GoalReach> {
        // Anger is stored by UUID rather than a strong entity reference. Resolve
        // the remembered offender in the reach phase so entity-island scheduling
        // keeps the same remote entity linked when the next tick resolves it.
        let links = self
            .anger
            .top_anger()
            .and_then(|(offender, _)| {
                let world = mob.get_entity().world.load();
                world
                    .get_entity_by_uuid(offender)
                    .map(|target| target.get_entity().entity_id)
                    .or_else(|| {
                        world
                            .get_player_by_uuid(offender)
                            .map(|player| player.entity_id())
                    })
            })
            .into_iter()
            .collect();
        Some(GoalReach {
            links,
            ..GoalReach::default()
        })
    }

    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        true
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.search_cooldown -= 1;
        if self.search_cooldown > 0 {
            return;
        }
        self.search_cooldown = 10;

        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        let _world = entity.world.load();

        if let Some((target, offender, hostile)) = self.resolve_target(mob) {
            let target_id = target.get_entity().entity_id;
            let current = mob_entity.get_target().map(|t| t.get_entity().entity_id);
            if current != Some(target_id) {
                mob.set_mob_target(Some(target.clone()), TargetReason::ClosestEntity);
            }
            if hostile
                && self
                    .last_hostile
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_ref()
                    != Some(&offender)
            {
                *self
                    .last_hostile
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(offender);
                // Vanilla skips the roar when the offender is within 5 blocks.
                let pos = entity.pos.load();
                let within_5 = target.get_entity().pos.load().squared_distance_to_vec(&pos) < 25.0;
                if !within_5 {
                    self.pending_roar.store(true, Ordering::Relaxed);
                    *self
                        .roar_target
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(offender);
                }
            }
        } else {
            if mob_entity.get_target().is_some() {
                mob.set_mob_target(None, TargetReason::ClosestEntity);
            }
            *self
                .last_hostile
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        }
    }
}

/// The warden's own vibration listener — it hears game events within 16
/// blocks and gains anger at their source.
struct WardenVibrationListener<'a>(&'a WardenEntity);

impl GameEventListener for WardenVibrationListener<'_> {
    fn listener_position(&self) -> Vector3<f64> {
        self.0.get_eye_pos()
    }

    fn listener_radius(&self) -> i32 {
        VIBRATION_LISTENER_RANGE
    }

    fn handle_game_event(
        &self,
        world: &World,
        _event: GameEvent,
        context: &GameEventContext<'_>,
        _source_position: Vector3<f64>,
    ) -> bool {
        let warden = self.0;
        let entity = &warden.mob_entity.living_entity.entity;
        if entity.is_removed() || entity.pose.load() == EntityPose::Digging {
            return false;
        }
        let Some(source) = context.source_entity else {
            return false;
        };
        if source.get_entity().entity_uuid == entity.entity_uuid {
            return false;
        }
        let projectile_origin = projectile::is_projectile(source.get_entity().entity_type);
        // The warden angers at whoever is behind the vibration: the projectile
        // itself points back at its shooter.
        let offender = if projectile_origin {
            source
                .get_owner_entity()
                .map(|owner| owner.get_entity().entity_uuid)
        } else {
            Some(source.get_entity().entity_uuid)
        };
        let Some(offender) = offender else {
            return false;
        };
        if offender == entity.entity_uuid {
            return false;
        }
        let Some((old, new)) =
            warden
                .anger
                .increase_anger_at_vibration(world, offender, projectile_origin)
        else {
            return false;
        };
        fire_anger_change(world, entity.entity_id, offender, old, new);
        world.send_entity_status(entity, EntityStatus::TendrilsShiver, ActorEventID::None);
        // Vanilla `AngerLevel`: AGITATED and ANGRY both use the angry listening sound.
        let sound = if warden.anger.max_anger() >= WardenAngerManager::ANGER_AGITATED_THRESHOLD {
            Sound::EntityWardenListeningAngry
        } else {
            Sound::EntityWardenListening
        };
        world.play_sound_fine(sound, SoundCategory::Hostile, &entity.pos.load(), 2.0, 1.0);
        true
    }
}

impl WardenEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let emerge_ticks = Arc::new(AtomicI32::new(0));
        let anger = Arc::new(WardenAngerManager::new());
        let sniff_ticks = Arc::new(AtomicI32::new(0));
        let next_sniff_age = Arc::new(AtomicI64::new(0));
        let roar_ticks = Arc::new(AtomicI32::new(0));
        let roar_target = Arc::new(Mutex::new(None));
        let pending_roar = Arc::new(AtomicBool::new(false));
        let dig_ticks = Arc::new(AtomicI32::new(0));
        let calm_ticks = Arc::new(AtomicI32::new(0));
        let sonic_charge_ticks = Arc::new(AtomicI32::new(0));
        let last_boom_age = Arc::new(AtomicI64::new(-SONIC_BOOM_RECOVERY_TICKS));
        let darkness_pulse = Arc::new(AtomicI32::new(0));
        let heartbeat_active = Arc::new(AtomicBool::new(false));

        let warden = Self {
            mob_entity,
            emerge_ticks: emerge_ticks.clone(),
            anger: anger.clone(),
            sniff_ticks: sniff_ticks.clone(),
            roar_ticks: roar_ticks.clone(),
            pending_roar: pending_roar.clone(),
            dig_ticks: dig_ticks.clone(),
            calm_ticks: calm_ticks,
            sonic_charge_ticks: sonic_charge_ticks.clone(),
            darkness_pulse: darkness_pulse,
            heartbeat_active: heartbeat_active,
        };
        let mob_arc = Arc::new(warden);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(EmergeGoal { emerge_ticks }));
            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(0, Box::new(DigGoal { dig_ticks }));
            goal_selector.add_goal(
                0,
                Box::new(RoarGoal {
                    roar_ticks,
                    roar_target: roar_target.clone(),
                    anger: anger.clone(),
                }),
            );
            goal_selector.add_goal(
                2,
                Box::new(SonicBoomGoal {
                    sonic_charge_ticks,
                    last_boom_age,
                }),
            );
            goal_selector.add_goal(3, Box::new(MeleeAttackGoal::new(1.0, true)));
            goal_selector.add_goal(
                4,
                Box::new(SniffGoal {
                    sniff_ticks,
                    next_sniff_age,
                    anger: anger.clone(),
                }),
            );
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(0.5)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(
                1,
                Box::new(AngerTargetGoal {
                    anger,
                    pending_roar,
                    roar_target,
                    last_hostile: Arc::new(Mutex::new(None)),
                    search_cooldown: 0,
                }),
            );
        };

        mob_arc
    }

    pub fn emerge(&self) {
        let entity = &self.mob_entity.living_entity.entity;
        entity.set_pose(EntityPose::Emerging);
        entity.set_bedrock_flag(entity_data_flag::EMERGING, true);
        self.emerge_ticks.store(EMERGE_DURATION, Ordering::Relaxed);
        entity.world.load().play_sound_fine(
            Sound::EntityWardenEmerge,
            SoundCategory::Hostile,
            &entity.pos.load(),
            5.0,
            1.0,
        );
    }

    pub fn apply_darkness_around(world: &World, position: Vector3<f64>, radius: f64) {
        for player in world.get_nearby_players(position, radius) {
            if !matches!(
                player.gamemode.load(),
                GameMode::Survival | GameMode::Adventure
            ) {
                continue;
            }
            let current = player.living_entity.get_effect(&StatusEffect::DARKNESS);
            if current.is_some_and(|effect| {
                effect.duration < 0 || effect.duration >= DARKNESS_DISPLAY_LIMIT
            }) {
                continue;
            }
            let darkness = Effect {
                effect_type: &StatusEffect::DARKNESS,
                duration: DARKNESS_DURATION,
                amplifier: 0,
                ambient: false,
                show_particles: false,
                show_icon: false,
                blend: true,
            };
            player.send_effect(&darkness);
            player.living_entity.add_effect(darkness);
        }
    }

    /// The warden's anger map, for listeners and the spawn tracker.
    pub fn anger(&self) -> &WardenAngerManager {
        &self.anger
    }
}

impl Mob for WardenEntity {
    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn remove_when_far_away(&self, _distance_sq: f64) -> bool {
        false
    }

    /// Vanilla `Warden.getAmbientSound` -> `AngerLevel.getAmbientSound`.
    fn get_ambient_sound(&self) -> Option<Sound> {
        let anger = self.anger.max_anger();
        Some(if anger >= ANGER_HOSTILE_THRESHOLD {
            Sound::EntityWardenAngry
        } else if anger >= WardenAngerManager::ANGER_AGITATED_THRESHOLD {
            Sound::EntityWardenAgitated
        } else {
            Sound::EntityWardenAmbient
        })
    }

    /// Vanilla `Warden.doHurtTarget`: swing animation (event 4) and a loud `attack_impact`
    /// before the damage.
    fn do_hurt_target(&self, target: &dyn EntityBase) -> bool {
        let entity = self.get_entity();
        entity.world.load().send_entity_status(
            entity,
            EntityStatus::StartAttacking,
            ActorEventID::StartAttacking,
        );
        self.play_entity_sound(
            Sound::EntityWardenAttackImpact,
            10.0,
            self.mob_entity.living_entity.get_pitch(),
        );
        self.get_mob_entity().try_attack(entity, target)
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let entity = &self.mob_entity.living_entity.entity;
        if entity.is_removed() {
            return;
        }
        let world = entity.world.load();

        // Anger decays 1 per second; CLIENT_ANGER_LEVEL is Java tracked data.
        self.anger.tick();
        entity.set_synced_data(
            rocketmc_data::tracked_data::warden::CLIENT_ANGER_LEVEL,
            self.anger.max_anger(),
        );

        // Vanilla darkness pulse: every 6 s, 20-block ovoid, unconditionally.
        let pulse = self.darkness_pulse.fetch_add(1, Ordering::Relaxed) + 1;
        if pulse >= DARKNESS_PULSE_INTERVAL {
            self.darkness_pulse.store(0, Ordering::Relaxed);
            Self::apply_darkness_around(&world, entity.pos.load(), DARKNESS_RADIUS);
        }

        // A queued roar starts once the warden is back on its feet.
        if self.pending_roar.load(Ordering::Relaxed)
            && self.roar_ticks.load(Ordering::Relaxed) == 0
            && self.emerge_ticks.load(Ordering::Relaxed) == 0
            && self.sniff_ticks.load(Ordering::Relaxed) == 0
            && self.sonic_charge_ticks.load(Ordering::Relaxed) == 0
            && entity.pose.load() == EntityPose::Standing
        {
            self.pending_roar.store(false, Ordering::Relaxed);
            self.roar_ticks.store(ROAR_DURATION, Ordering::Relaxed);
        }

        // Calm tracking for the dig cycle.
        let busy = self.anger.is_agitated()
            || self.mob_entity.get_target().is_some()
            || self.pending_roar.load(Ordering::Relaxed)
            || self.sniff_ticks.load(Ordering::Relaxed) > 0
            || self.roar_ticks.load(Ordering::Relaxed) > 0
            || self.emerge_ticks.load(Ordering::Relaxed) > 0
            || self.sonic_charge_ticks.load(Ordering::Relaxed) > 0;
        if busy {
            self.calm_ticks.store(0, Ordering::Relaxed);
        } else {
            let calm = self.calm_ticks.fetch_add(1, Ordering::Relaxed) + 1;
            if calm == DIG_CALM_TICKS && entity.pose.load() == EntityPose::Standing {
                self.dig_ticks.store(DIG_DURATION, Ordering::Relaxed);
            }
        }

        // Bedrock heartbeat: Bedrock clients pulse the warden model (and play
        // the default heartbeat sound) from the heartbeat interval actor-data
        // key; Java renders it client-side from the darkness effect the server
        // already applies. Flip the key on while an anger target exists.
        let agitated = self.anger.top_anger().is_some() || self.mob_entity.get_target().is_some();
        if agitated != self.heartbeat_active.swap(agitated, Ordering::Relaxed) {
            let mut metadata = SyncedActorDataList(std::collections::HashMap::new());
            metadata.set(
                entity_data_key::HEARTBEAT_INTERVAL_TICKS,
                MetadataValue::Int(if agitated { 10 } else { 0 }),
            );
            entity.send_bedrock_actor_data(&metadata);
        }
    }

    fn on_damage(&self, _damage_type: DamageType, source: Option<&dyn EntityBase>) {
        let Some(source) = source else {
            return;
        };
        let entity = &self.mob_entity.living_entity.entity;
        let world = entity.world.load();
        // Vanilla angers at the shooter behind a projectile, always +100.
        let offender = if projectile::is_projectile(source.get_entity().entity_type) {
            source
                .get_owner_entity()
                .map(|owner| owner.get_entity().entity_uuid)
        } else {
            Some(source.get_entity().entity_uuid)
        };
        let Some(offender) = offender else {
            return;
        };
        if offender == entity.entity_uuid {
            return;
        }
        let (old, new) = self.anger.increase_anger_at_attack(offender);
        fire_anger_change(&world, entity.entity_id, offender, old, new);
        world.send_entity_status(entity, EntityStatus::TendrilsShiver, ActorEventID::None);
    }

    fn on_attack(&self, target: &dyn EntityBase) {
        // Direct contact: +35 with the 1 s cooldown.
        let entity = &self.mob_entity.living_entity.entity;
        let world = entity.world.load();
        let offender = target.get_entity().entity_uuid;
        if offender == entity.entity_uuid {
            return;
        }
        if let Some((old, new)) = self.anger.increase_anger_at_contact(&world, offender) {
            fire_anger_change(&world, entity.entity_id, offender, old, new);
        }
    }

    fn pre_damage(&self, _damage_type: DamageType, _source: Option<&dyn EntityBase>) -> bool {
        // Vanilla: emerging and digging wardens are invulnerable to ordinary damage.
        !matches!(
            self.mob_entity.living_entity.entity.pose.load(),
            EntityPose::Emerging | EntityPose::Digging
        )
    }

    fn for_each_game_event_listener(&self, visit: &mut dyn FnMut(&dyn GameEventListener)) {
        visit(&WardenVibrationListener(self));
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        self.anger.write_nbt(nbt);
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.anger.read_nbt(nbt);
    }

    fn mob_is_pushable(&self) -> bool {
        let pose = self.mob_entity.living_entity.entity.pose.load();
        pose != EntityPose::Digging
            && pose != EntityPose::Emerging
            && self.mob_entity.living_entity.is_pushable()
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityWardenStep, 10.0, 1.0);
    }

    /// Vanilla `Mob.checkSpawnObstruction`: no liquid in the bounding box and
    /// no *building-blocking* entity (`LevelReader.isUnobstructed`) inside it.
    ///
    /// Vanilla does NOT require the 0.9x2.9 box to be free of block
    /// collisions here: `SpawnUtil.trySpawnMob(.. ON_TOP_OF_COLLIDER ..)` only
    /// checks the single block above the floor, and the warden then emerges /
    /// is pushed out. Requiring an empty 2.9-tall space made shrieker-summoned
    /// wardens fail in the tight alcoves of the ancient city, so no warden
    /// ever spawned at warning level 4.
    fn check_spawn_obstruction(&self, world: &World) -> bool {
        let entity = &self.mob_entity.living_entity.entity;
        let bounding_box = entity.bounding_box.load();
        if world.contains_any_liquid(bounding_box) {
            return false;
        }
        let root_vehicle = entity.root_vehicle_id();
        let unobstructed = |other: &dyn EntityBase| {
            let other = other.get_entity();
            !other.is_alive() || !other.blocks_building || other.root_vehicle_id() == root_vehicle
        };
        world
            .get_entities_at_box(&bounding_box)
            .iter()
            .all(|other| unobstructed(other.as_ref()))
            && world
                .get_players_at_box(&bounding_box)
                .iter()
                .all(|player| player.is_spectator() || unobstructed(player.as_ref()))
    }
}

#[cfg(test)]
mod warden_regression_tests {
    use super::{
        DIG_CALM_TICKS, DIG_DURATION, EMERGE_DURATION, ROAR_DURATION, SNIFF_DURATION,
        SONIC_BOOM_CHARGE, SONIC_BOOM_RECOVERY_TICKS, sonic_boom_particle_positions,
        warden_can_dig,
    };
    use rocketmc_util::math::vector3::Vector3;

    #[test]
    fn lifecycle_and_sonic_boom_timers_match_requested_ticks() {
        assert_eq!(EMERGE_DURATION, 134);
        assert_eq!(DIG_DURATION, 100);
        assert_eq!(DIG_CALM_TICKS, 1200);
        assert_eq!(SNIFF_DURATION, 84);
        assert_eq!(ROAR_DURATION, 84);
        assert_eq!(SONIC_BOOM_CHARGE, 34);
        assert_eq!(SONIC_BOOM_RECOVERY_TICKS, 26);
    }

    #[test]
    fn named_or_persistent_wardens_cannot_enter_dig_despawn() {
        assert!(warden_can_dig(false, false));
        assert!(!warden_can_dig(true, false));
        assert!(!warden_can_dig(false, true));
        assert!(!warden_can_dig(true, true));
    }

    #[tokio::test]
    async fn warden_is_exempt_from_distance_despawn_and_immune_while_emerging_or_digging()
    -> Result<(), Box<dyn std::error::Error>> {
        use super::{DigGoal, SniffGoal, SonicBoomGoal, WardenAngerManager, WardenEntity};
        use crate::entity::{Entity, ai::goal::Goal, ai::test_support::world, mob::Mob};
        use rocketmc_data::damage::DamageType;
        use rocketmc_data::entity::{EntityPose, EntityType};
        use rocketmc_util::text::TextComponent;
        use std::sync::{
            Arc,
            atomic::{AtomicI32, AtomicI64, Ordering},
        };

        let folder = tempfile::tempdir()?;
        let world = world(&folder);
        let warden = WardenEntity::new(Entity::new(
            world.clone(),
            Vector3::new(0.0, 64.0, 0.0),
            &EntityType::WARDEN,
        ));

        assert!(!warden.remove_when_far_away(f64::MAX));
        let entity = &warden.mob_entity.living_entity.entity;

        let sniff_ticks = Arc::new(AtomicI32::new(84));
        let mut sniff_goal = SniffGoal {
            sniff_ticks: sniff_ticks.clone(),
            next_sniff_age: Arc::new(AtomicI64::new(0)),
            anger: Arc::new(WardenAngerManager::new()),
        };
        assert!(sniff_goal.should_continue(warden.as_ref()));
        sniff_ticks.store(0, Ordering::Relaxed);
        assert!(!sniff_goal.should_continue(warden.as_ref()));

        let sonic_ticks = Arc::new(AtomicI32::new(34));
        let mut sonic_goal = SonicBoomGoal {
            sonic_charge_ticks: sonic_ticks.clone(),
            last_boom_age: Arc::new(AtomicI64::new(-26)),
        };
        assert!(sonic_goal.should_continue(warden.as_ref()));
        sonic_ticks.store(0, Ordering::Relaxed);
        assert!(!sonic_goal.should_continue(warden.as_ref()));

        let dig_ticks = Arc::new(AtomicI32::new(100));
        let mut dig_goal = DigGoal {
            dig_ticks: dig_ticks.clone(),
        };
        assert!(dig_goal.should_continue(warden.as_ref()));
        entity.set_custom_name(TextComponent::text("Persistent Warden"));
        assert!(!dig_goal.should_continue(warden.as_ref()));
        dig_goal.stop(warden.as_ref());
        assert_eq!(dig_ticks.load(Ordering::Relaxed), 0);
        assert_eq!(entity.pose.load(), EntityPose::Standing);

        entity.set_pose(EntityPose::Emerging);
        assert!(!warden.pre_damage(DamageType::PLAYER_ATTACK, None));
        entity.set_pose(EntityPose::Digging);
        assert!(!warden.pre_damage(DamageType::PLAYER_ATTACK, None));
        entity.set_pose(EntityPose::Standing);
        assert!(warden.pre_damage(DamageType::PLAYER_ATTACK, None));

        world.level.shutdown().await;
        Ok(())
    }

    #[test]
    fn emergence_goal_advances_on_every_ai_pass() {
        use super::EmergeGoal;
        use crate::entity::ai::goal::Goal;
        use std::sync::{Arc, atomic::AtomicI32};

        let mut goal = EmergeGoal {
            emerge_ticks: Arc::new(AtomicI32::new(EMERGE_DURATION)),
        };
        assert!(goal.should_run_every_tick());
    }

    #[test]
    fn sonic_boom_particles_are_spaced_one_block_apart() {
        let positions =
            sonic_boom_particle_positions(Vector3::new(0.0, 0.0, 0.0), Vector3::new(3.0, 0.0, 0.0));
        assert_eq!(positions.len(), 3);
        assert_eq!(positions[0], Vector3::new(1.0, 0.0, 0.0));
        assert_eq!(positions[1], Vector3::new(2.0, 0.0, 0.0));
        assert_eq!(positions[2], Vector3::new(3.0, 0.0, 0.0));
    }
}
