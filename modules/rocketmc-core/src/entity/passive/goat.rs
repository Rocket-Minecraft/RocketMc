use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, AtomicI32, Ordering},
};

use rand::RngExt;
use rocketmc_data::BlockState;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::{
    Entity, EntityBase,
    ageable::{AgeableData, AgeableMob},
    ai::goal::{
        Controls, Goal, breed::BreedGoal, escape_danger::EscapeDangerGoal,
        follow_parent::FollowParentGoal, look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal, swim::SwimGoal, tempt::TemptGoal,
        wander_around::WanderAroundGoal,
    },
    custom_sound::CustomSound,
    mob::{Mob, MobEntity},
    passive::animal::Animal,
    player::Player,
};

const TEMPT_ITEMS: &[&Item] = &[&Item::WHEAT];

pub struct GoatEntity {
    pub mob_entity: MobEntity,
    pub ageable_data: AgeableData,
    pub is_screaming: AtomicBool,
    pub has_left_horn: AtomicBool,
    pub has_right_horn: AtomicBool,
    ram_cooldown_ticks: AtomicI32,
    long_jump_cooldown_ticks: AtomicI32,
}

impl GoatEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let goat = Self {
            mob_entity,
            ageable_data: AgeableData::default(),
            is_screaming: AtomicBool::new(false),
            has_left_horn: AtomicBool::new(true),
            has_right_horn: AtomicBool::new(true),
            ram_cooldown_ticks: AtomicI32::new(0),
            long_jump_cooldown_ticks: AtomicI32::new(0),
        };
        let mob_arc = Arc::new(goat);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(1, EscapeDangerGoal::new(2.0));
            goal_selector.add_goal(1, Box::new(GoatRamGoal::new(Arc::downgrade(&mob_arc))));
            goal_selector.add_goal(2, BreedGoal::new(1.0));
            goal_selector.add_goal(3, Box::new(TemptGoal::new(1.25, TEMPT_ITEMS, false)));
            goal_selector.add_goal(4, Box::new(FollowParentGoal::new(1.25)));
            goal_selector.add_goal(5, Box::new(GoatLongJumpGoal::new(Arc::downgrade(&mob_arc))));
            goal_selector.add_goal(6, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                7,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 6.0),
            );
            goal_selector.add_goal(8, Box::new(RandomLookAroundGoal::default()));
        };

        mob_arc
    }

    #[must_use]
    pub fn is_screaming(&self) -> bool {
        self.is_screaming.load(Ordering::Relaxed)
    }

    pub fn set_screaming(&self, screaming: bool) {
        self.is_screaming.store(screaming, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::goat::DATA_IS_SCREAMING_GOAT,
            screaming,
        );
    }

    #[must_use]
    pub fn has_left_horn(&self) -> bool {
        self.has_left_horn.load(Ordering::Relaxed)
    }

    pub fn set_has_left_horn(&self, has_horn: bool) {
        self.has_left_horn.store(has_horn, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::goat::DATA_HAS_LEFT_HORN,
            has_horn,
        );
    }

    #[must_use]
    pub fn has_right_horn(&self) -> bool {
        self.has_right_horn.load(Ordering::Relaxed)
    }

    pub fn set_has_right_horn(&self, has_horn: bool) {
        self.has_right_horn.store(has_horn, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::goat::DATA_HAS_RIGHT_HORN,
            has_horn,
        );
    }
}

const GOAT_RAM_PREPARATION_TICKS: i32 = 20;
const GOAT_RAM_CHARGE_TICKS: i32 = 20;
const GOAT_RAM_SEARCH_RADIUS: f64 = 10.0;
const GOAT_RAM_COOLDOWN_MIN: i32 = 600;
const GOAT_RAM_COOLDOWN_MAX: i32 = 1200;
const GOAT_LONG_JUMP_COOLDOWN_MIN: i32 = 100;
const GOAT_LONG_JUMP_COOLDOWN_MAX: i32 = 140;
const GOAT_BEDROCK_LONG_JUMP_SOUND: &str = "component.jump_to_block";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RamPhase {
    Preparing,
    Charging,
    Finished,
}

const fn ram_phase_after_tick(phase: RamPhase, ticks_remaining: i32) -> (RamPhase, i32) {
    if ticks_remaining > 1 {
        (phase, ticks_remaining - 1)
    } else {
        match phase {
            RamPhase::Preparing => (RamPhase::Charging, GOAT_RAM_CHARGE_TICKS),
            RamPhase::Charging | RamPhase::Finished => (RamPhase::Finished, 0),
        }
    }
}

fn jump_velocity(direction: Vector3<f64>) -> Vector3<f64> {
    let horizontal = direction.horizontal_length();
    if horizontal <= f64::EPSILON {
        return Vector3::new(0.0, 0.75, 0.0);
    }
    Vector3::new(
        direction.x / horizontal * 0.85,
        0.75,
        direction.z / horizontal * 0.85,
    )
}

struct GoatRamGoal {
    goat: Weak<GoatEntity>,
    target_id: AtomicI32,
    phase: RamPhase,
    ticks_remaining: i32,
    charge_direction: Vector3<f64>,
}

impl GoatRamGoal {
    const fn new(goat: Weak<GoatEntity>) -> Self {
        Self {
            goat,
            target_id: AtomicI32::new(-1),
            phase: RamPhase::Finished,
            ticks_remaining: 0,
            charge_direction: Vector3::new(0.0, 0.0, 0.0),
        }
    }

    fn choose_target(&self, mob: &dyn Mob) -> Option<i32> {
        let entity = mob.get_entity();
        let world = entity.world.load();
        let area =
            entity
                .bounding_box
                .load()
                .expand(GOAT_RAM_SEARCH_RADIUS, 4.0, GOAT_RAM_SEARCH_RADIUS);
        let mut candidates: Vec<Arc<dyn EntityBase>> = world.get_entities_at_box(&area);
        candidates.extend(
            world
                .get_players_at_box(&area)
                .into_iter()
                .map(|player| player as Arc<dyn EntityBase>),
        );
        candidates
            .into_iter()
            .filter(|candidate| {
                let other = candidate.get_entity();
                other.entity_id != entity.entity_id
                    && other.is_alive()
                    && candidate.get_living_entity().is_some()
                    && entity.pos.load().squared_distance_to_vec(&other.pos.load()) >= 16.0
                    && mob.has_line_of_sight(other)
            })
            .min_by(|left, right| {
                entity
                    .pos
                    .load()
                    .squared_distance_to_vec(&left.get_entity().pos.load())
                    .total_cmp(
                        &entity
                            .pos
                            .load()
                            .squared_distance_to_vec(&right.get_entity().pos.load()),
                    )
            })
            .map(|candidate| candidate.get_entity().entity_id)
    }

    fn play_goat_sound(
        &self,
        goat: &GoatEntity,
        normal: Sound,
        screaming: Sound,
        bedrock: &'static str,
        bedrock_screaming: &'static str,
    ) {
        let entity = goat.get_entity();
        self.play_bedrock_if_audible(
            entity,
            if goat.is_screaming() {
                bedrock_screaming
            } else {
                bedrock
            },
        );
        goat.play_entity_sound(
            if goat.is_screaming() {
                screaming
            } else {
                normal
            },
            1.0,
            1.0,
        );
    }

    fn play_bedrock_if_audible(&self, entity: &Entity, sound: &'static str) {
        if !entity.is_silent() {
            entity
                .world
                .load()
                .play_bedrock_level_sound(sound, &entity.pos.load(), 0);
        }
    }

    fn impact_target(&mut self, goat: &GoatEntity, target: &dyn EntityBase) {
        let entity = goat.get_entity();
        let target_entity = target.get_entity();
        let velocity = target_entity.velocity.load();
        let knockback = self.charge_direction * 2.5;
        target_entity.set_velocity(Vector3::new(
            velocity.x + knockback.x,
            velocity.y.max(0.35),
            velocity.z + knockback.z,
        ));
        let _ = goat.do_hurt_target(target);
        let sound = if goat.is_screaming() {
            Sound::EntityGoatScreamingRamImpact
        } else {
            Sound::EntityGoatRamImpact
        };
        goat.play_entity_sound(sound, 1.0, 1.0);
        self.play_bedrock_if_audible(
            entity,
            if goat.is_screaming() {
                "mob.goat.ram_impact.screamer"
            } else {
                "mob.goat.ram_impact"
            },
        );
        self.phase = RamPhase::Finished;
        self.ticks_remaining = 0;
    }

    fn break_horn_on_wall(&self, goat: &GoatEntity) {
        let (drop_left, drop_right) = match (goat.has_left_horn(), goat.has_right_horn()) {
            (true, true) => {
                if rand::rng().random::<bool>() {
                    (true, false)
                } else {
                    (false, true)
                }
            }
            (true, false) => (true, false),
            (false, true) => (false, true),
            (false, false) => (false, false),
        };
        if !drop_left && !drop_right {
            return;
        }
        if drop_left {
            goat.set_has_left_horn(false);
        }
        if drop_right {
            goat.set_has_right_horn(false);
        }
        goat.get_entity()
            .spawn_at_location(ItemStack::new(1, &Item::GOAT_HORN));
        let entity = goat.get_entity();
        goat.play_entity_sound(Sound::EntityGoatHornBreak, 1.0, 1.0);
        if !entity.is_silent() {
            entity.world.load().play_bedrock_level_sound(
                "mob.goat.horn_break",
                &entity.pos.load(),
                0,
            );
        }
    }
}

impl Goal for GoatRamGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(goat) = self.goat.upgrade() else {
            return false;
        };
        if goat.is_baby()
            || goat.ram_cooldown_ticks.load(Ordering::Relaxed) > 0
            || mob.get_entity().touching_water.load(Ordering::Relaxed)
            || mob.get_random().random_range(0..100) != 0
        {
            return false;
        }
        let Some(target) = self.choose_target(mob) else {
            return false;
        };
        self.target_id.store(target, Ordering::Relaxed);
        true
    }

    fn start(&mut self, _mob: &dyn Mob) {
        self.phase = RamPhase::Preparing;
        self.ticks_remaining = GOAT_RAM_PREPARATION_TICKS;
        if let Some(goat) = self.goat.upgrade() {
            self.play_goat_sound(
                &goat,
                Sound::EntityGoatPrepareRam,
                Sound::EntityGoatScreamingPrepareRam,
                "mob.goat.prepare_ram",
                "mob.goat.prepare_ram.screamer",
            );
        }
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.phase != RamPhase::Finished
            && self.target_id.load(Ordering::Relaxed) >= 0
            && mob.get_entity().is_alive()
    }

    fn tick(&mut self, _mob: &dyn Mob) {
        let Some(goat) = self.goat.upgrade() else {
            self.phase = RamPhase::Finished;
            return;
        };
        let entity = goat.get_entity();
        let world = entity.world.load();
        let Some(target) = world.get_entity_by_id(self.target_id.load(Ordering::Relaxed)) else {
            self.phase = RamPhase::Finished;
            return;
        };
        if !target.get_entity().is_alive() {
            self.phase = RamPhase::Finished;
            return;
        }
        if self.phase == RamPhase::Preparing {
            let (phase, remaining) = ram_phase_after_tick(self.phase, self.ticks_remaining);
            self.phase = phase;
            self.ticks_remaining = remaining;
            if phase == RamPhase::Charging {
                let delta = target.get_entity().pos.load().sub(&entity.pos.load());
                let length = delta.horizontal_length();
                if length > f64::EPSILON {
                    self.charge_direction = Vector3::new(delta.x / length, 0.0, delta.z / length);
                }
            }
            return;
        }
        if self.phase != RamPhase::Charging {
            return;
        }
        let target_entity = target.get_entity();
        let delta = target_entity.pos.load().sub(&entity.pos.load());
        let distance = delta.horizontal_length();
        if distance > 0.01 {
            self.charge_direction = Vector3::new(delta.x / distance, 0.0, delta.z / distance);
        }
        let old_velocity = entity.velocity.load();
        entity.set_velocity(Vector3::new(
            self.charge_direction.x * 1.25,
            old_velocity.y,
            self.charge_direction.z * 1.25,
        ));
        if entity
            .bounding_box
            .load()
            .expand(0.3, 0.3, 0.3)
            .intersects(&target_entity.bounding_box.load())
        {
            self.impact_target(&goat, target.as_ref());
            return;
        }
        if entity.horizontal_collision.load(Ordering::Relaxed) {
            let forward = BlockPos::new(
                entity.block_pos.load().0.x + self.charge_direction.x.round() as i32,
                entity.block_pos.load().0.y,
                entity.block_pos.load().0.z + self.charge_direction.z.round() as i32,
            );
            if world.get_block_state(&forward).is_solid() {
                self.break_horn_on_wall(&goat);
            }
            self.phase = RamPhase::Finished;
            return;
        }
        self.ticks_remaining -= 1;
        if self.ticks_remaining <= 0 {
            self.phase = RamPhase::Finished;
        }
    }

    fn stop(&mut self, _mob: &dyn Mob) {
        if let Some(goat) = self.goat.upgrade() {
            let cooldown = goat
                .get_random()
                .random_range(GOAT_RAM_COOLDOWN_MIN..=GOAT_RAM_COOLDOWN_MAX);
            goat.ram_cooldown_ticks.store(cooldown, Ordering::Relaxed);
            goat.get_mob_entity().steered().navigator().stop();
        }
        self.target_id.store(-1, Ordering::Relaxed);
        self.phase = RamPhase::Finished;
        self.ticks_remaining = 0;
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK | Controls::JUMP
    }
}

struct GoatLongJumpGoal {
    goat: Weak<GoatEntity>,
    jump_ticks: i32,
    landing_target: Option<BlockPos>,
}

impl GoatLongJumpGoal {
    const fn new(goat: Weak<GoatEntity>) -> Self {
        Self {
            goat,
            jump_ticks: 0,
            landing_target: None,
        }
    }
}

const fn is_safe_landing(ground_solid: bool, feet_clear: bool, head_clear: bool) -> bool {
    ground_solid && feet_clear && head_clear
}

fn find_long_jump_target(mob: &dyn Mob) -> Option<BlockPos> {
    let entity = mob.get_entity();
    let world = entity.world.load();
    let origin = entity.block_pos.load();
    let mut random = mob.get_random();

    for _ in 0..10 {
        let angle = random.random::<f64>() * std::f64::consts::TAU;
        let distance = random.random_range(4.0..=7.0);
        let dy = random.random_range(-1..=1);
        let landing = BlockPos::new(
            (f64::from(origin.0.x) + angle.cos() * distance).round() as i32,
            origin.0.y + dy,
            (f64::from(origin.0.z) + angle.sin() * distance).round() as i32,
        );
        let ground = BlockPos::new(landing.0.x, landing.0.y - 1, landing.0.z);
        let head = BlockPos::new(landing.0.x, landing.0.y + 1, landing.0.z);
        if is_safe_landing(
            world.get_block_state(&ground).is_solid(),
            world.get_block_state(&landing).is_air(),
            world.get_block_state(&head).is_air(),
        ) {
            return Some(landing);
        }
    }
    None
}

impl Goal for GoatLongJumpGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(goat) = self.goat.upgrade() else {
            return false;
        };
        if !mob.get_entity().on_ground.load(Ordering::Relaxed)
            || mob.get_entity().touching_water.load(Ordering::Relaxed)
            || goat.long_jump_cooldown_ticks.load(Ordering::Relaxed) > 0
            || goat.ram_cooldown_ticks.load(Ordering::Relaxed) > 0
            || mob.get_random().random_range(0..120) != 0
        {
            return false;
        }
        self.landing_target = find_long_jump_target(mob);
        self.landing_target.is_some()
    }

    fn start(&mut self, mob: &dyn Mob) {
        let Some(goat) = self.goat.upgrade() else {
            return;
        };
        let Some(target) = self.landing_target else {
            return;
        };
        let position = mob.get_entity().pos.load();
        let direction = Vector3::new(
            f64::from(target.0.x) + 0.5 - position.x,
            0.0,
            f64::from(target.0.z) + 0.5 - position.z,
        );
        let mut random = mob.get_random();
        mob.get_entity().set_velocity(jump_velocity(direction));
        self.jump_ticks = 0;
        let cooldown =
            random.random_range(GOAT_LONG_JUMP_COOLDOWN_MIN..=GOAT_LONG_JUMP_COOLDOWN_MAX);
        goat.long_jump_cooldown_ticks
            .store(cooldown, Ordering::Relaxed);
        let sound = if goat.is_screaming() {
            Sound::EntityGoatScreamingLongJump
        } else {
            Sound::EntityGoatLongJump
        };
        goat.play_entity_sound(sound, 1.0, 1.0);
        let entity = goat.get_entity();
        if !entity.is_silent() {
            entity.world.load().play_bedrock_level_sound(
                GOAT_BEDROCK_LONG_JUMP_SOUND,
                &entity.pos.load(),
                0,
            );
        }
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        if mob.get_entity().on_ground.load(Ordering::Relaxed) || self.jump_ticks >= 40 {
            self.landing_target = None;
            false
        } else {
            true
        }
    }

    fn tick(&mut self, _mob: &dyn Mob) {
        self.jump_ticks += 1;
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::JUMP
    }
}

impl AgeableMob for GoatEntity {
    fn get_ageable_data(&self) -> &AgeableData {
        &self.ageable_data
    }
}

impl Animal for GoatEntity {
    fn play_eating_sound(&self) {
        let sound = if self.is_screaming() {
            Sound::EntityGoatScreamingEat
        } else {
            Sound::EntityGoatEat
        };
        let pitch = 0.8 + self.get_random().random::<f32>() * 0.4;
        self.play_entity_sound(sound, 1.0, pitch);
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity
                .world
                .load()
                .play_bedrock_level_sound("mob.goat.eat", &entity.pos.load(), 0);
        }
    }

    fn is_food(&self, item_stack: &ItemStack) -> bool {
        item_stack.item.has_tag(&tag::Item::MINECRAFT_GOAT_FOOD)
            || TEMPT_ITEMS.iter().any(|i| i.id == item_stack.item.id)
    }
}

impl CustomSound for GoatEntity {
    fn death_sound(&self) -> Option<Sound> {
        Some(if self.is_screaming() {
            Sound::EntityGoatScreamingDeath
        } else {
            Sound::EntityGoatDeath
        })
    }

    fn hurt_sound(&self) -> Option<Sound> {
        Some(if self.is_screaming() {
            Sound::EntityGoatScreamingHurt
        } else {
            Sound::EntityGoatHurt
        })
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some(if self.is_screaming() {
            "mob.goat.death.screamer"
        } else {
            "mob.goat.death"
        })
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some(if self.is_screaming() {
            "mob.goat.hurt.screamer"
        } else {
            "mob.goat.hurt"
        })
    }
}

impl Mob for GoatEntity {
    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let _ =
            self.ram_cooldown_ticks
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |ticks| {
                    Some((ticks - 1).max(0))
                });
        let _ = self.long_jump_cooldown_ticks.fetch_update(
            Ordering::Relaxed,
            Ordering::Relaxed,
            |ticks| Some((ticks - 1).max(0)),
        );
    }

    /// Vanilla `Goat.getAmbientSound`: screaming goats use their own ambient sound.
    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(if self.is_screaming() {
            Sound::EntityGoatScreamingAmbient
        } else {
            Sound::EntityGoatAmbient
        })
    }

    fn play_ambient_sound(&self) {
        let entity = self.get_entity();
        if let Some(sound) = self.get_ambient_sound() {
            self.make_sound(sound);
        }
        if !entity.is_silent() {
            entity.world.load().play_bedrock_level_sound(
                if self.is_screaming() {
                    "mob.goat.ambient.screamer"
                } else {
                    "mob.goat.ambient"
                },
                &entity.pos.load(),
                0,
            );
        }
    }

    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn player_tick_range(&self) -> f64 {
        GOAT_RAM_SEARCH_RADIUS
    }

    fn additional_tick_movement(&self) -> f64 {
        1.25
    }

    fn calculate_fall_damage(&self, fall_distance: f32, damage_modifier: f32) -> i32 {
        self.mob_entity
            .living_entity
            .base_fall_damage(fall_distance, damage_modifier)
            - 10
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityGoatStep, 0.15, 1.0);
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity
                .world
                .load()
                .play_bedrock_level_sound("mob.goat.step", &entity.pos.load(), 0);
        }
    }

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_bool("IsScreamingGoat", self.is_screaming());
        nbt.put_bool("HasLeftHorn", self.has_left_horn());
        nbt.put_bool("HasRightHorn", self.has_right_horn());
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(screaming) = nbt.get_bool("IsScreamingGoat") {
            self.set_screaming(screaming);
        }
        if let Some(left) = nbt.get_bool("HasLeftHorn") {
            self.set_has_left_horn(left);
        }
        if let Some(right) = nbt.get_bool("HasRightHorn") {
            self.set_has_right_horn(right);
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if is_baby {
            entity.set_synced_data(rocketmc_data::tracked_data::goat::DATA_BABY_ID, true);
        }
        entity.set_synced_data(
            rocketmc_data::tracked_data::goat::DATA_IS_SCREAMING_GOAT,
            self.is_screaming(),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::goat::DATA_HAS_LEFT_HORN,
            self.has_left_horn(),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::goat::DATA_HAS_RIGHT_HORN,
            self.has_right_horn(),
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        let item = item_stack.get_item();
        if item == &Item::BUCKET && !self.is_baby() {
            item_stack.decrement_unless_creative(player.gamemode.load(), 1);
            let entity = self.get_entity();
            let world = entity.world.load();
            let sound = if self.is_screaming() {
                Sound::EntityGoatScreamingMilk
            } else {
                Sound::EntityGoatMilk
            };
            world.play_sound(sound, SoundCategory::Neutral, &entity.pos.load());
            return true;
        }

        self.animal_interact(player, item_stack)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        GOAT_BEDROCK_LONG_JUMP_SOUND, GOAT_LONG_JUMP_COOLDOWN_MAX, GOAT_LONG_JUMP_COOLDOWN_MIN,
        GOAT_RAM_PREPARATION_TICKS, RamPhase, is_safe_landing, jump_velocity, ram_phase_after_tick,
    };
    use rocketmc_util::math::vector3::Vector3;

    #[test]
    fn goat_ram_transitions_from_prepare_to_charge_to_finished() {
        assert_eq!(
            ram_phase_after_tick(RamPhase::Preparing, 1),
            (RamPhase::Charging, 20)
        );
        assert_eq!(
            ram_phase_after_tick(RamPhase::Charging, 1),
            (RamPhase::Finished, 0)
        );
        assert_eq!(GOAT_RAM_PREPARATION_TICKS, 20);
    }

    #[test]
    fn goat_long_jump_velocity_is_horizontal_and_normalized() {
        let velocity = jump_velocity(Vector3::new(3.0, 0.0, 4.0));
        assert!((velocity.horizontal_length() - 0.85).abs() < 1.0e-9);
        assert_eq!(velocity.y, 0.75);
        assert_eq!(
            GOAT_LONG_JUMP_COOLDOWN_MAX - GOAT_LONG_JUMP_COOLDOWN_MIN,
            40
        );
    }

    #[test]
    fn goat_long_jump_requires_a_clear_two_block_landing_space() {
        assert!(is_safe_landing(true, true, true));
        assert!(!is_safe_landing(false, true, true));
        assert!(!is_safe_landing(true, false, true));
        assert!(!is_safe_landing(true, true, false));
    }

    #[test]
    fn goat_long_jump_uses_the_bedrock_jump_to_block_event() {
        assert_eq!(GOAT_BEDROCK_LONG_JUMP_SOUND, "component.jump_to_block");
    }
}
