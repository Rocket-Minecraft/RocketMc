use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Weak};

use rand::RngExt;
use rocketmc_data::attributes::Attributes;
use rocketmc_data::damage::DamageType;
use rocketmc_data::entity::EntityType;
use rocketmc_data::fluid::Fluid;
use rocketmc_data::sound::Sound;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_data::tracked_data;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::boundingbox::BoundingBox;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::chunk::ChunkHeightmapType;

use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::projectile::fireball::FireballEntity;
use crate::entity::{
    Entity, EntityBase,
    ai::{
        control::{Control, MoveControlTrait, move_control::Operation},
        goal::{Controls, Goal},
    },
    custom_sound::CustomSound,
    mob::{Mob, MobEntity},
};
use crate::world::World;

const GHAST_HUNTS: &[Hunt] = &[Hunt::new(1, TargetMatch::Type(&EntityType::PLAYER), true)
    .matching(hunting::within_four_blocks_height)];

/// Vanilla `GhastMoveControl` multiplies `FLYING_SPEED` by this factor.
const GHAST_MOVE_ACCELERATION_MULTIPLIER: f64 = 5.0 / 3.0;
const GHAST_LOOK_RANGE_SQUARED: f64 = 4096.0;
const GHAST_AMBIENT_SOUND_INTERVAL: i32 = 80;
const GHAST_SOUND_VOLUME: f32 = 5.0;
const GHAST_RANDOM_TARGET_ATTEMPTS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GhastSoundCue {
    Ambient,
    Hurt,
    Death,
    Warning,
    Shoot,
}

const fn ghast_java_sound(cue: GhastSoundCue) -> Sound {
    match cue {
        GhastSoundCue::Ambient => Sound::EntityGhastAmbient,
        GhastSoundCue::Hurt => Sound::EntityGhastHurt,
        GhastSoundCue::Death => Sound::EntityGhastDeath,
        GhastSoundCue::Warning => Sound::EntityGhastWarn,
        GhastSoundCue::Shoot => Sound::EntityGhastShoot,
    }
}

const fn ghast_bedrock_sound(cue: GhastSoundCue) -> &'static str {
    match cue {
        GhastSoundCue::Ambient => "mob.ghast.moan",
        GhastSoundCue::Hurt => "mob.ghast.scream",
        GhastSoundCue::Death => "mob.ghast.death",
        GhastSoundCue::Warning => "mob.ghast.charge",
        GhastSoundCue::Shoot => "mob.ghast.fireball",
    }
}

fn ghast_facing_yaw(
    position: Vector3<f64>,
    velocity: Vector3<f64>,
    target_position: Option<Vector3<f64>>,
) -> Option<f32> {
    if let Some(target_position) = target_position {
        if position.squared_distance_to_vec(&target_position) >= GHAST_LOOK_RANGE_SQUARED {
            return None;
        }

        let dx = target_position.x - position.x;
        let dz = target_position.z - position.z;
        return Some((-dx.atan2(dz).to_degrees()) as f32);
    }

    Some((-velocity.x.atan2(velocity.z).to_degrees()) as f32)
}

fn ghast_acceleration(flying_speed: f64) -> f64 {
    flying_speed * GHAST_MOVE_ACCELERATION_MULTIPLIER
}

fn ghast_should_choose_flight_target(has_wanted: bool, distance_squared: f64) -> bool {
    !has_wanted || distance_squared < 1.0 || distance_squared > 3600.0
}

const fn ghast_next_move_delay(current: i32, random_extra: i32) -> (i32, bool) {
    if current <= 0 {
        (current - 1 + random_extra + 2, true)
    } else {
        (current - 1, false)
    }
}

const fn ghast_fluid_blocks_path(fluid_id: u16, touching_water: bool, touching_lava: bool) -> bool {
    (fluid_id == Fluid::WATER.id && !touching_water)
        || (fluid_id == Fluid::LAVA.id && !touching_lava)
}

fn ghast_path_intersects_shape(
    start: Vector3<f64>,
    travel: Vector3<f64>,
    start_bounds: BoundingBox,
    shape: BoundingBox,
    width: f64,
    height: f64,
) -> bool {
    // Java skips blocks already overlapping the Ghast's starting AABB.
    if shape.intersects(&start_bounds) {
        return false;
    }

    // Minkowski-expand the obstacle by the Ghast dimensions and trace its base point.
    let half_width = width / 2.0;
    let expanded_shape = BoundingBox::new(
        Vector3::new(
            shape.min.x - half_width,
            shape.min.y - height,
            shape.min.z - half_width,
        ),
        Vector3::new(
            shape.max.x + half_width,
            shape.max.y,
            shape.max.z + half_width,
        ),
    );
    expanded_shape.ray_intersection(start, travel).is_some()
}

fn ghast_can_reach(mob: &dyn Mob, travel: Vector3<f64>, careful: bool) -> bool {
    let entity = mob.get_entity();
    let start = entity.pos.load();
    let start_bounds = entity.bounding_box.load();
    let swept_bounds = start_bounds.minmax(&start_bounds.shift(travel));
    let dimensions = entity.entity_dimension.load();
    let width = f64::from(dimensions.width);
    let height = f64::from(dimensions.height);
    let world = entity.world.load();

    // Vanilla careful mode (the happy ghast): every block in the destination
    // bounding box inflated by one block must be traversable without precise
    // collision information - air, or an empty collision shape, and neither a
    // `minecraft:happy_ghast_avoids` block nor a fluid (water and lava always
    // block the destination check; `canPathThroughWater`/`canPathThroughLava`
    // are false there).
    if careful {
        let destination = start_bounds.shift(travel).expand_all(1.0);
        let min = BlockPos::floored_v(destination.min);
        let max = BlockPos::floored_v(destination.max.add_raw(-1.0e-7, -1.0e-7, -1.0e-7));
        for block_pos in BlockPos::iterate(min, max) {
            let (block, state) = world.get_block_and_state(&block_pos);
            if state.is_air() {
                continue;
            }
            if block.has_tag(&tag::Block::MINECRAFT_HAPPY_GHAST_AVOIDS) {
                return false;
            }
            if !world.get_fluid_and_fluid_state(&block_pos).1.is_empty {
                return false;
            }
            // A block with no collision boxes has an empty collision shape.
            if state.get_block_collision_shapes().next().is_some() {
                return false;
            }
        }
    }

    let (collisions, _) = world.get_block_collisions(swept_bounds, mob);

    if collisions
        .into_iter()
        .any(|shape| ghast_path_intersects_shape(start, travel, start_bounds, shape, width, height))
    {
        return false;
    }

    // GhastMoveControl cannot path through water or lava unless already in that fluid.
    let min = BlockPos::floored_v(swept_bounds.min);
    let max = BlockPos::floored_v(swept_bounds.max.add_raw(-1.0e-7, -1.0e-7, -1.0e-7));
    let touching_water = entity.touching_water.load(Ordering::Relaxed);
    let touching_lava = entity.touching_lava.load(Ordering::Relaxed);
    for block_pos in BlockPos::iterate(min, max) {
        // Vanilla careful mode also refuses to sweep through
        // `minecraft:happy_ghast_avoids` blocks (e.g. fire has no collision
        // shape, so the shape sweep above would not see it).
        if careful {
            let (block, _) = world.get_block_and_state(&block_pos);
            if block.has_tag(&tag::Block::MINECRAFT_HAPPY_GHAST_AVOIDS)
                && !start_bounds.intersects(&BoundingBox::from_block(&block_pos))
            {
                return false;
            }
        }

        let (fluid, fluid_state) = world.get_fluid_and_fluid_state(&block_pos);
        if fluid_state.is_empty {
            continue;
        }

        if !ghast_fluid_blocks_path(fluid.id, touching_water, touching_lava) {
            continue;
        }

        let x = f64::from(block_pos.0.x);
        let y = f64::from(block_pos.0.y);
        let z = f64::from(block_pos.0.z);
        let fluid_shape = BoundingBox::new(
            Vector3::new(x, y, z),
            Vector3::new(x + 1.0, y + f64::from(fluid_state.height), z + 1.0),
        );
        if ghast_path_intersects_shape(start, travel, start_bounds, fluid_shape, width, height) {
            return false;
        }
    }

    true
}

fn ghast_adjust_target_height(
    current_y: f64,
    candidate_y: f64,
    heightmap_y: i32,
    min_y: i32,
) -> f64 {
    if heightmap_y < candidate_y.floor() as i32 && heightmap_y > min_y {
        current_y - (current_y - candidate_y).abs()
    } else {
        candidate_y
    }
}

fn random_ghast_flight_candidate(position: Vector3<f64>) -> Vector3<f64> {
    let mut rng = rand::rng();
    let mut offset = || (f64::from(rng.random::<f32>()) * 2.0 - 1.0) * 16.0;
    Vector3::new(
        position.x + offset(),
        position.y + offset(),
        position.z + offset(),
    )
}

/// Vanilla `Ghast.RandomFloatAroundGoal.isGoodTarget`: with a positive
/// `distanceToBlocks` the target block itself must be air and some non-air
/// block must exist within `1..distanceToBlocks` along one of the six axes,
/// which keeps the wanderer near terrain. `distanceToBlocks <= 0` accepts
/// every target.
fn ghast_is_good_target(world: &World, target: Vector3<f64>, distance_to_blocks: i32) -> bool {
    if distance_to_blocks <= 0 {
        return true;
    }
    let pos = BlockPos::floored_v(target);
    if !world.get_block_state(&pos).is_air() {
        return false;
    }
    for axis in 0..3 {
        for sign in [-1, 1] {
            for i in 1..distance_to_blocks {
                let mut offset = [0; 3];
                offset[axis] = sign * i;
                let block_pos = BlockPos::new(
                    pos.0.x + offset[0],
                    pos.0.y + offset[1],
                    pos.0.z + offset[2],
                );
                if !world.get_block_state(&block_pos).is_air() {
                    return true;
                }
            }
        }
    }
    false
}

fn choose_ghast_flight_target(mob: &dyn Mob, distance_to_blocks: i32) -> Vector3<f64> {
    let entity = mob.get_entity();
    let position = entity.pos.load();
    let world = entity.world.load();
    let mob_entity = mob.get_mob_entity();
    let mut result: Option<Vector3<f64>> = None;
    for _ in 0..GHAST_RANDOM_TARGET_ATTEMPTS {
        let candidate = random_ghast_flight_candidate(position);
        let candidate_block = BlockPos::floored_v(candidate);
        if mob_entity.has_position_target()
            && !mob_entity.is_in_position_target_range_pos(&candidate_block)
        {
            // Vanilla `chooseRandomPositionWithRestriction` returns null for
            // out-of-home candidates, which also clears the running result.
            result = None;
            continue;
        }
        result = Some(candidate);
        if ghast_is_good_target(&world, candidate, distance_to_blocks) {
            return candidate;
        }
    }

    // Vanilla falls back to the last in-home candidate (or a fresh
    // unrestricted random position when every attempt was out of home), then
    // reflects a candidate above the motion-blocking heightmap below the mob.
    let candidate = result.unwrap_or_else(|| random_ghast_flight_candidate(position));
    let candidate_block = BlockPos::floored_v(candidate);
    let heightmap_y = world.get_heightmap_height(
        ChunkHeightmapType::MotionBlocking,
        candidate_block.0.x,
        candidate_block.0.z,
    );
    Vector3::new(
        candidate.x,
        ghast_adjust_target_height(position.y, candidate.y, heightmap_y, world.get_bottom_y()),
        candidate.z,
    )
}

pub struct GhastEntity {
    pub mob_entity: MobEntity,
    pub is_charging: AtomicBool,
    pub explosion_power: AtomicU8,
}

impl GhastEntity {
    pub const DEFAULT_EXPLOSION_POWER: u8 = 1;
    pub const XP_REWARD: u32 = 5;

    pub fn new(entity: Entity) -> Arc<Self> {
        let mut mob_entity = MobEntity::new(entity);
        *mob_entity
            .move_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Box::new(GhastMoveControl::default());
        let ghast = Self {
            mob_entity,
            is_charging: AtomicBool::new(false),
            explosion_power: AtomicU8::new(Self::DEFAULT_EXPLOSION_POWER),
        };

        let mob_arc = Arc::new(ghast);

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            // Priority 5: Random floating around
            let mob_dyn: Arc<dyn Mob> = mob_arc.clone();
            goal_selector.add_goal(
                5,
                Box::new(RandomFloatAroundGoal::new(Arc::downgrade(&mob_dyn))),
            );

            // Priority 7: Face target / movement direction
            goal_selector.add_goal(7, Box::new(GhastLookGoal::new()));

            // Priority 7: Shoot large fireballs at target
            goal_selector.add_goal(
                7,
                Box::new(GhastShootFireballGoal::new(Arc::downgrade(&mob_arc))),
            );

            let target_selector = &mob_arc.mob_entity.target_selector;

            // Priority 1: Target nearest player within vertical proximity
            hunting::apply(target_selector, &mob_arc.mob_entity, GHAST_HUNTS);
        };

        mob_arc
    }

    pub fn set_charging(&self, charging: bool) {
        self.is_charging.store(charging, Ordering::Relaxed);
        let entity = &self.mob_entity.living_entity.entity;
        entity.set_synced_data(tracked_data::ghast::DATA_IS_CHARGING, charging);
    }

    #[must_use]
    pub fn is_charging(&self) -> bool {
        self.is_charging.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn get_explosion_power(&self) -> u8 {
        self.explosion_power.load(Ordering::Relaxed)
    }

    pub fn set_explosion_power(&self, power: u8) {
        self.explosion_power.store(power, Ordering::Relaxed);
    }

    #[must_use]
    pub fn check_ghast_spawn_rules(world: &World, pos: &BlockPos) -> bool {
        if world.level_info.load().difficulty == rocketmc_util::Difficulty::Peaceful {
            return false;
        }
        if rand::random_range(0..20) != 0 {
            return false;
        }
        let state = world.get_block_state(pos);
        state.is_air()
    }
}

impl CustomSound for GhastEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        Some(ghast_java_sound(GhastSoundCue::Hurt))
    }

    fn death_sound(&self) -> Option<Sound> {
        Some(ghast_java_sound(GhastSoundCue::Death))
    }

    fn sound_volume(&self) -> f32 {
        GHAST_SOUND_VOLUME
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some(ghast_bedrock_sound(GhastSoundCue::Hurt))
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some(ghast_bedrock_sound(GhastSoundCue::Death))
    }
}

impl Mob for GhastEntity {
    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(ghast_java_sound(GhastSoundCue::Ambient))
    }

    fn get_ambient_sound_interval(&self) -> i32 {
        // Java and Bedrock both use a four-second ambient interval in the target data version.
        GHAST_AMBIENT_SOUND_INTERVAL
    }

    fn play_ambient_sound(&self) {
        self.make_sound(ghast_java_sound(GhastSoundCue::Ambient));
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity.world.load().play_bedrock_level_sound(
                ghast_bedrock_sound(GhastSoundCue::Ambient),
                &entity.pos.load(),
                0,
            );
        }
    }

    fn additional_tick_movement(&self) -> f64 {
        // Include the full vanilla pre-travel acceleration in the conservative island bound.
        ghast_acceleration(
            self.mob_entity
                .living_entity
                .get_attribute_value(&Attributes::FLYING_SPEED),
        )
    }

    fn mob_support_quad_leash_as_holder(&self) -> bool {
        true
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn on_climbable(&self) -> bool {
        false
    }

    fn get_mob_gravity(&self) -> f64 {
        0.0 // Ghasts fly, no gravity applied in standard travel
    }

    fn travel(&self, caller: &dyn EntityBase) -> bool {
        // Java Ghast.travel delegates to LivingEntity.travelFlying; this also applies the
        // edition's normal air/water/lava drag instead of the grounded mob travel path.
        self.mob_entity.living_entity.travel_flying(caller);
        true
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        if self.is_charging() {
            entity.set_synced_data(tracked_data::ghast::DATA_IS_CHARGING, true);
        }
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        let power = self.get_explosion_power();
        nbt.put_byte("ExplosionPower", i8::try_from(power).unwrap_or(1));
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(power) = nbt.get_byte("ExplosionPower") {
            self.set_explosion_power(u8::try_from(power).unwrap_or(Self::DEFAULT_EXPLOSION_POWER));
        }
    }

    fn modify_incoming_damage(&self, amount: f32, damage_type: DamageType) -> f32 {
        if damage_type.id == DamageType::FIREBALL.id {
            1000.0
        } else {
            amount
        }
    }

    fn xp_reward(&self) -> u32 {
        Self::XP_REWARD
    }
}

pub struct GhastLookGoal {
    goal_control: Controls,
}

impl Default for GhastLookGoal {
    fn default() -> Self {
        Self {
            goal_control: Controls::LOOK,
        }
    }
}

impl GhastLookGoal {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl Goal for GhastLookGoal {
    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        true
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        let position = entity.pos.load();
        let velocity = entity.velocity.load();
        let target_position = mob_entity
            .get_target()
            .map(|target| target.get_entity().pos.load());

        if let Some(yaw) = ghast_facing_yaw(position, velocity, target_position) {
            // Vanilla Ghast.faceMovementDirection snaps both body and entity yaw.
            entity.yaw.store(yaw);
            entity.body_yaw.store(yaw);
        }
    }

    fn controls(&self) -> Controls {
        self.goal_control
    }
}

pub struct GhastShootFireballGoal {
    ghast: Weak<GhastEntity>,
    charge_time: i32,
}

impl GhastShootFireballGoal {
    #[must_use]
    pub const fn new(ghast: Weak<GhastEntity>) -> Self {
        Self {
            ghast,
            charge_time: 0,
        }
    }
}

impl Goal for GhastShootFireballGoal {
    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        let Some(ghast) = self.ghast.upgrade() else {
            return false;
        };
        let target = ghast.mob_entity.get_target();
        target.is_some_and(|t| t.get_entity().is_alive())
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        let Some(ghast) = self.ghast.upgrade() else {
            return false;
        };
        let target = ghast.mob_entity.get_target();
        target.is_some_and(|t| t.get_entity().is_alive())
    }

    fn start(&mut self, _mob: &dyn Mob) {
        self.charge_time = 0;
    }

    fn stop(&mut self, _mob: &dyn Mob) {
        if let Some(ghast) = self.ghast.upgrade() {
            ghast.set_charging(false);
        }
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(ghast) = self.ghast.upgrade() else {
            return;
        };

        let target_opt = ghast.mob_entity.get_target();
        let Some(target) = target_opt else {
            return;
        };

        let entity = &ghast.mob_entity.living_entity.entity;
        let ghast_pos = entity.pos.load();
        let target_pos = target.get_entity().pos.load();
        let dist_sq = ghast_pos.squared_distance_to_vec(&target_pos);

        // Vanilla `GhastShootFireballGoal.tick` only charges with a clear line of sight.
        if dist_sq < 4096.0 && mob.has_line_of_sight(target.get_entity()) {
            let world = entity.world.load();
            self.charge_time += 1;

            // Vanilla fires levelEvent 1015 / 1016 (volume 10 on the client, heard from afar)
            // unless the ghast is silent.
            if self.charge_time == 10 && !entity.is_silent() {
                world.play_sound_fine(
                    rocketmc_data::sound::Sound::EntityGhastWarn,
                    rocketmc_data::sound::SoundCategory::Hostile,
                    &ghast_pos,
                    10.0,
                    1.0,
                );
                world.play_bedrock_level_sound(
                    ghast_bedrock_sound(GhastSoundCue::Warning),
                    &ghast_pos,
                    0,
                );
            }

            if self.charge_time == 20 {
                if !entity.is_silent() {
                    world.play_sound_fine(
                        rocketmc_data::sound::Sound::EntityGhastShoot,
                        rocketmc_data::sound::SoundCategory::Hostile,
                        &ghast_pos,
                        10.0,
                        1.0,
                    );
                    world.play_bedrock_level_sound(
                        ghast_bedrock_sound(GhastSoundCue::Shoot),
                        &ghast_pos,
                        0,
                    );
                }

                let yaw_rad = f64::from(entity.yaw.load()).to_radians();
                let pitch_rad = f64::from(entity.pitch.load()).to_radians();
                let view_x = -pitch_rad.cos() * yaw_rad.sin();
                let view_z = pitch_rad.cos() * yaw_rad.cos();

                let spawn_pos = Vector3::new(
                    ghast_pos.x + view_x * 4.0,
                    ghast_pos.y + 2.5,
                    ghast_pos.z + view_z * 4.0,
                );

                let target_y = target_pos.y + target.get_entity().get_eye_height() * 0.5;
                let dir_x = target_pos.x - spawn_pos.x;
                let dir_y = target_y - spawn_pos.y;
                let dir_z = target_pos.z - spawn_pos.z;
                let direction = Vector3::new(dir_x, dir_y, dir_z);

                let fireball_base = Entity::from_uuid(
                    uuid::Uuid::new_v4(),
                    world.clone(),
                    spawn_pos,
                    &EntityType::FIREBALL,
                );

                let fireball = FireballEntity::new_shot(fireball_base, entity, direction);
                fireball
                    .explosion_power
                    .store(f32::from(ghast.get_explosion_power()), Ordering::Relaxed);

                world.spawn_entity_non_save(Arc::new(fireball));
                self.charge_time = -40;
            }
        } else if self.charge_time > 0 {
            self.charge_time -= 1;
        }

        ghast.set_charging(self.charge_time > 10);
    }

    fn controls(&self) -> Controls {
        Controls::empty()
    }
}

/// Vanilla `Ghast.GhastMoveControl`. The regular ghast uses the plain form
/// (`careful = false`, never stopped); the adult happy ghast passes
/// `careful = true` plus a `shouldBeStopped` supplier that freezes it while a
/// player stands above it.
pub(crate) struct GhastMoveControl {
    wanted_position: Vector3<f64>,
    operation: Operation,
    float_duration: i32,
    careful: bool,
    should_be_stopped: fn(&dyn Mob) -> bool,
}

impl Default for GhastMoveControl {
    fn default() -> Self {
        Self {
            wanted_position: Vector3::default(),
            operation: Operation::Wait,
            float_duration: 0,
            careful: false,
            should_be_stopped: never_stopped,
        }
    }
}

const fn never_stopped(_mob: &dyn Mob) -> bool {
    false
}

impl GhastMoveControl {
    #[must_use]
    pub(crate) const fn careful(should_be_stopped: fn(&dyn Mob) -> bool) -> Self {
        Self {
            wanted_position: Vector3::new(0.0, 0.0, 0.0),
            operation: Operation::Wait,
            float_duration: 0,
            careful: true,
            should_be_stopped,
        }
    }
}

impl Control for GhastMoveControl {}

impl MoveControlTrait for GhastMoveControl {
    fn tick(&mut self, mob: &dyn Mob) {
        // Vanilla honours `shouldBeStopped` before the MOVE_TO branch: the
        // operation becomes WAIT and the mob stops in place.
        if (self.should_be_stopped)(mob) {
            self.operation = Operation::Wait;
            mob.get_entity().velocity.store(Vector3::default());
        }

        if self.operation != Operation::MoveTo {
            return;
        }

        let random_extra = if self.float_duration <= 0 {
            rand::random_range(0..=4)
        } else {
            0
        };
        let (next_duration, should_accelerate) =
            ghast_next_move_delay(self.float_duration, random_extra);
        self.float_duration = next_duration;
        if !should_accelerate {
            return;
        }

        let entity = mob.get_entity();
        let position = entity.pos.load();
        let travel = Vector3::new(
            self.wanted_position.x - position.x,
            self.wanted_position.y - position.y,
            self.wanted_position.z - position.z,
        );

        if !ghast_can_reach(mob, travel, self.careful) {
            self.operation = Operation::Wait;
            return;
        }

        let flying_speed = mob
            .get_mob_entity()
            .living_entity
            .get_attribute_value(&Attributes::FLYING_SPEED);
        let acceleration = ghast_acceleration(flying_speed);
        let delta = travel.normalize();
        let velocity = entity.velocity.load();
        entity.velocity.store(Vector3::new(
            velocity.x + delta.x * acceleration,
            velocity.y + delta.y * acceleration,
            velocity.z + delta.z * acceleration,
        ));
    }

    fn set_wanted_position(&mut self, x: f64, y: f64, z: f64, _speed_modifier: f64) {
        self.wanted_position = Vector3::new(x, y, z);
        self.operation = Operation::MoveTo;
    }

    fn set_wait(&mut self) {
        self.operation = Operation::Wait;
    }

    fn has_wanted(&self) -> bool {
        self.operation == Operation::MoveTo
    }

    fn get_wanted_position(&self) -> Vector3<f64> {
        self.wanted_position
    }
}

/// Vanilla `Ghast.RandomFloatAroundGoal`: a one-shot goal that picks a
/// random flight target and hands it to the move control. The regular ghast
/// uses `distanceToBlocks = 0`; the adult happy ghast passes 16 so it stays
/// near terrain instead of drifting into the open sky.
pub struct RandomFloatAroundGoal {
    mob: Weak<dyn Mob>,
    distance_to_blocks: i32,
}

impl RandomFloatAroundGoal {
    #[must_use]
    pub const fn new(mob: Weak<dyn Mob>) -> Self {
        Self {
            mob,
            distance_to_blocks: 0,
        }
    }

    /// Vanilla `RandomFloatAroundGoal(mob, distanceToBlocks)` for mobs other
    /// than the regular ghast (the adult happy ghast uses 16).
    #[must_use]
    pub const fn for_mob(mob: Weak<dyn Mob>, distance_to_blocks: i32) -> Self {
        Self {
            mob,
            distance_to_blocks,
        }
    }
}

impl Goal for RandomFloatAroundGoal {
    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        let Some(ghast) = self.mob.upgrade() else {
            return false;
        };
        let move_control = ghast
            .get_mob_entity()
            .move_control
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !move_control.has_wanted() {
            return true;
        }
        let position = ghast.get_entity().pos.load();
        let wanted_position = move_control.get_wanted_position();
        let distance_squared = position.squared_distance_to_vec(&wanted_position);
        ghast_should_choose_flight_target(true, distance_squared)
    }

    fn start(&mut self, _mob: &dyn Mob) {
        let Some(mob) = self.mob.upgrade() else {
            return;
        };
        let target = choose_ghast_flight_target(mob.as_ref(), self.distance_to_blocks);
        mob.get_mob_entity()
            .move_control
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set_wanted_position(target.x, target.y, target.z, 1.0);
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        false
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghast_facing_matches_vanilla_target_and_movement_rules() {
        let position = Vector3::new(0.0, 0.0, 0.0);
        let velocity = Vector3::new(1.0, 0.0, 0.0);
        let nearby_target = Vector3::new(0.0, 0.0, 10.0);
        assert_eq!(
            ghast_facing_yaw(position, velocity, Some(nearby_target)),
            Some(0.0)
        );

        let distant_target = Vector3::new(0.0, 0.0, 65.0);
        assert_eq!(
            ghast_facing_yaw(position, velocity, Some(distant_target)),
            None
        );
        assert_eq!(ghast_facing_yaw(position, velocity, None), Some(-90.0));
        assert_eq!(
            ghast_facing_yaw(position, Vector3::default(), None),
            Some(0.0)
        );
    }

    #[test]
    fn ghast_flight_acceleration_uses_live_flying_speed_multiplier() {
        assert!((ghast_acceleration(0.06) - 0.1).abs() < 1.0e-12);
        assert!((ghast_acceleration(0.3) - 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn ghast_move_control_blocks_entering_water_or_lava_unless_already_submerged() {
        assert!(ghast_fluid_blocks_path(Fluid::WATER.id, false, false));
        assert!(!ghast_fluid_blocks_path(Fluid::WATER.id, true, false));
        assert!(ghast_fluid_blocks_path(Fluid::LAVA.id, false, false));
        assert!(!ghast_fluid_blocks_path(Fluid::LAVA.id, false, true));
        assert!(!ghast_fluid_blocks_path(Fluid::EMPTY.id, false, false));
    }

    #[test]
    fn ghast_move_control_reproduces_vanilla_post_decrement_delay() {
        assert_eq!(ghast_next_move_delay(0, 0), (1, true));
        assert_eq!(ghast_next_move_delay(0, 4), (5, true));
        assert_eq!(ghast_next_move_delay(3, 4), (2, false));
    }

    #[test]
    fn ghast_flight_target_reflects_below_motion_blocking_heightmap() {
        assert_eq!(ghast_adjust_target_height(20.0, 40.0, 30, -64), 0.0);
        assert_eq!(ghast_adjust_target_height(20.0, 10.0, 30, -64), 10.0);
        assert_eq!(ghast_adjust_target_height(20.0, 40.0, -64, -64), 40.0);
        assert_eq!(ghast_adjust_target_height(20.0, 40.0, 40, -64), 40.0);
    }

    #[test]
    fn ghast_random_flight_goal_retargets_at_vanilla_distance_bounds() {
        assert!(ghast_should_choose_flight_target(false, 100.0));
        assert!(ghast_should_choose_flight_target(true, 0.99));
        assert!(!ghast_should_choose_flight_target(true, 1.0));
        assert!(!ghast_should_choose_flight_target(true, 3600.0));
        assert!(ghast_should_choose_flight_target(true, 3600.01));
    }

    #[test]
    fn ghast_path_check_detects_blocked_and_clear_minkowski_paths() {
        let start = Vector3::new(0.0, 0.0, 0.0);
        let travel = Vector3::new(5.0, 0.0, 0.0);
        let start_bounds =
            BoundingBox::new(Vector3::new(-0.5, 0.0, -0.5), Vector3::new(0.5, 1.0, 0.5));
        let blocking_shape =
            BoundingBox::new(Vector3::new(2.0, 0.0, -0.25), Vector3::new(3.0, 2.0, 0.25));
        let off_path_shape =
            BoundingBox::new(Vector3::new(2.0, 0.0, 2.0), Vector3::new(3.0, 2.0, 3.0));
        assert!(ghast_path_intersects_shape(
            start,
            travel,
            start_bounds,
            blocking_shape,
            1.0,
            1.0,
        ));
        assert!(!ghast_path_intersects_shape(
            start,
            travel,
            start_bounds,
            off_path_shape,
            1.0,
            1.0,
        ));
    }

    #[test]
    fn ghast_path_check_ignores_shapes_already_intersecting_start_bounds() {
        let start = Vector3::new(0.0, 0.0, 0.0);
        let travel = Vector3::new(5.0, 0.0, 0.0);
        let start_bounds =
            BoundingBox::new(Vector3::new(-0.5, 0.0, -0.5), Vector3::new(0.5, 1.0, 0.5));
        let overlapping_shape = BoundingBox::new(
            Vector3::new(-0.25, 0.0, -0.25),
            Vector3::new(0.75, 1.5, 0.75),
        );
        assert!(!ghast_path_intersects_shape(
            start,
            travel,
            start_bounds,
            overlapping_shape,
            1.0,
            1.0,
        ));
    }

    #[test]
    fn ghast_vocal_sound_cues_map_to_java_and_bedrock_identifiers() {
        assert_eq!(
            ghast_java_sound(GhastSoundCue::Ambient),
            Sound::EntityGhastAmbient
        );
        assert_eq!(
            ghast_java_sound(GhastSoundCue::Hurt),
            Sound::EntityGhastHurt
        );
        assert_eq!(
            ghast_java_sound(GhastSoundCue::Death),
            Sound::EntityGhastDeath
        );
        assert_eq!(
            ghast_java_sound(GhastSoundCue::Warning),
            Sound::EntityGhastWarn
        );
        assert_eq!(
            ghast_java_sound(GhastSoundCue::Shoot),
            Sound::EntityGhastShoot
        );

        assert_eq!(
            ghast_bedrock_sound(GhastSoundCue::Ambient),
            "mob.ghast.moan"
        );
        assert_eq!(ghast_bedrock_sound(GhastSoundCue::Hurt), "mob.ghast.scream");
        assert_eq!(ghast_bedrock_sound(GhastSoundCue::Death), "mob.ghast.death");
        assert_eq!(
            ghast_bedrock_sound(GhastSoundCue::Warning),
            "mob.ghast.charge"
        );
        assert_eq!(
            ghast_bedrock_sound(GhastSoundCue::Shoot),
            "mob.ghast.fireball"
        );
        assert_eq!(GHAST_SOUND_VOLUME, 5.0);
    }

    #[test]
    fn ghast_ambient_sound_interval_is_four_seconds() {
        assert_eq!(GHAST_AMBIENT_SOUND_INTERVAL, 80);
        assert_eq!(
            MobEntity::DEFAULT_AMBIENT_SOUND_INTERVAL,
            GHAST_AMBIENT_SOUND_INTERVAL
        );
    }
}
