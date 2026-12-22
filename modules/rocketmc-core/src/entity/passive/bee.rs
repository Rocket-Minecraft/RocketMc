use std::sync::{
    Arc, Weak,
    atomic::{AtomicI32, AtomicU8, Ordering},
};

use rocketmc_data::BlockState;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::poi_type::PoiType;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_nbt::tag::NbtTag;
use rocketmc_util::math::position::BlockPos;

use crate::block::entities::beehive::BeehiveBlockEntity;
use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::goal::{Controls, Goal, enter_hive::EnterHiveGoal};
use crate::entity::ai::pathfinder::NavigatorGoal;
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::{
    Entity, EntityBase,
    ageable::{AgeableData, AgeableMob},
    ai::control::{
        Control, LookControlTrait, flying_move_control::FlyingMoveControl,
        look_control::LookControl,
    },
    ai::goal::{
        active_target::TargetCondition, breed::BreedGoal, follow_parent::FollowParentGoal,
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        melee_attack::MeleeAttackGoal, reset_universal_anger::ResetUniversalAngerGoal,
        revenge::RevengeGoal, swim::SwimGoal, tempt::TemptGoal, wander_around::WanderAroundGoal,
    },
    ai::pathfinder::Navigator,
    mob::{
        Mob, MobEntity,
        neutral::{NeutralData, NeutralMob},
    },
    passive::animal::Animal,
    player::Player,
};
use rand::RngExt;

pub const FLAG_ROLL: u8 = 2;
pub const FLAG_HAS_STUNG: u8 = 4;
pub const FLAG_HAS_NECTAR: u8 = 8;

/// Vanilla `Bee.TICKS_PER_FLAP`, `Mth.ceil(1.4959966F)`.
const TICKS_PER_FLAP: i32 = 2;

fn is_angry(mob: &dyn Mob) -> bool {
    mob.as_neutral().is_some_and(NeutralMob::is_angry)
}

/// Angry and still holding its stinger.
fn can_sting(mob: &dyn Mob) -> bool {
    is_angry(mob)
        && !mob
            .cast_any()
            .downcast_ref::<BeeEntity>()
            .is_some_and(BeeEntity::has_stung)
}

const BEE_HUNTS: &[Hunt] = &[Hunt::new(2, TargetMatch::Type(&EntityType::PLAYER), true)
    .when(TargetCondition::AngryAt)
    .gated_by(can_sting)];

pub struct BeeEntity {
    pub mob_entity: MobEntity,
    pub ageable_data: AgeableData,
    pub neutral_data: NeutralData,
    pub flags: AtomicU8,
    pub ticks_without_nectar: AtomicI32,
    pub cannot_enter_hive_ticks: AtomicI32,
    pub crops_grown_since_pollination: AtomicI32,
    pub time_since_sting: AtomicI32,
    /// Vanilla `Bee.hivePos`: the hive or nest this bee lives in.
    pub hive_pos: std::sync::Mutex<Option<BlockPos>>,
}

impl BeeEntity {
    /// Vanilla searches hives within 48 blocks of the bee.
    pub const HIVE_SEARCH_RADIUS: i32 = 48;

    pub fn new(entity: Entity) -> Arc<Self> {
        let mut mob_entity = MobEntity::new(entity);
        *mob_entity
            .move_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Box::new(FlyingMoveControl::new(20, true));
        *mob_entity
            .look_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Box::new(BeeLookControl::default());
        let navigator = mob_entity
            .navigator
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *navigator = Navigator::flying();
        navigator.set_can_open_doors(false);
        navigator.set_can_float(false);
        navigator.set_required_path_length(48.0);
        let bee = Self {
            mob_entity,
            ageable_data: AgeableData::default(),
            neutral_data: NeutralData::default(),
            flags: AtomicU8::new(0),
            ticks_without_nectar: AtomicI32::new(0),
            cannot_enter_hive_ticks: AtomicI32::new(0),
            crops_grown_since_pollination: AtomicI32::new(0),
            time_since_sting: AtomicI32::new(0),
            hive_pos: std::sync::Mutex::new(None),
        };
        let mob_arc = Arc::new(bee);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(
                0,
                Box::new(MeleeAttackGoal::new(1.4, true).gated_by(can_sting)),
            );
            // Vanilla `Bee.BeeEnterHiveGoal`: fly home and enter the hive at
            // night, in rain, or with collected nectar.
            goal_selector.add_goal(2, Box::new(EnterHiveGoal::new(1.0)));
            goal_selector.add_goal(2, BreedGoal::new(1.0));
            goal_selector.add_goal(3, Box::new(TemptGoal::new(1.25, &[], false)));
            goal_selector.add_goal(4, Box::new(BeePollinateGoal::default()));
            goal_selector.add_goal(5, Box::new(FollowParentGoal::new(1.25)));
            goal_selector.add_goal(8, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(9, Box::new(SwimGoal::default()));
            goal_selector.add_goal(
                10,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 6.0),
            );
            goal_selector.add_goal(11, Box::new(RandomLookAroundGoal::default()));
        };

        {
            let target_selector = &mob_arc.mob_entity.target_selector;

            // Vanilla BeeHurtByOtherGoal.
            target_selector.add_goal(
                1,
                Box::new(
                    RevengeGoal::new(true)
                        .alerting_others()
                        .alerting_in_sight()
                        .continuing_while(is_angry),
                ),
            );
            hunting::apply(target_selector, &mob_arc.mob_entity, BEE_HUNTS);
            target_selector.add_goal(3, ResetUniversalAngerGoal::new(true));
        };

        mob_arc
    }

    #[must_use]
    pub fn has_flag(&self, flag: u8) -> bool {
        (self.flags.load(Ordering::Relaxed) & flag) != 0
    }

    pub fn set_flag(&self, flag: u8, val: bool) {
        let current = self.flags.load(Ordering::Relaxed);
        let new_flags = if val { current | flag } else { current & !flag };
        self.flags.store(new_flags, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::bee::DATA_FLAGS_ID,
            new_flags as i8,
        );
    }

    #[must_use]
    pub fn has_nectar(&self) -> bool {
        self.has_flag(FLAG_HAS_NECTAR)
    }

    pub fn set_has_nectar(&self, val: bool) {
        self.set_flag(FLAG_HAS_NECTAR, val);
    }

    #[must_use]
    pub fn has_stung(&self) -> bool {
        self.has_flag(FLAG_HAS_STUNG)
    }

    pub fn set_has_stung(&self, val: bool) {
        self.set_flag(FLAG_HAS_STUNG, val);
    }

    #[must_use]
    pub fn is_rolling(&self) -> bool {
        self.has_flag(FLAG_ROLL)
    }

    pub fn set_rolling(&self, val: bool) {
        self.set_flag(FLAG_ROLL, val);
    }

    #[must_use]
    pub fn get_hive_pos(&self) -> Option<BlockPos> {
        *self
            .hive_pos
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn set_hive_pos(&self, pos: Option<BlockPos>) {
        *self
            .hive_pos
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = pos;
    }

    /// Vanilla `Bee.wantsToEnterHive`: at night, in rain, or once nectar has
    /// been collected the bee heads home, unless it just left the hive.
    #[must_use]
    pub fn wants_to_enter_hive(&self) -> bool {
        if self.cannot_enter_hive_ticks.load(Ordering::Relaxed) > 0 {
            return false;
        }
        if self.has_nectar() {
            return true;
        }
        let world = self.get_entity().world.load();
        let night = world
            .level_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_night();
        night || world.is_raining()
    }

    /// Vanilla keeps a `hive` POI memory: bees adopt the closest hive or nest
    /// within 48 blocks when they have no home yet.
    ///
    /// Returns `false` when no hive is around.
    pub fn refresh_hive_pos(&self) -> bool {
        let entity = self.get_entity();
        let world = entity.world.load();
        let center = entity.block_pos.load();
        let hive = world
            .portal_poi
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .find_closest(
                &|poi_type| poi_type == PoiType::Beehive || poi_type == PoiType::BeeNest,
                &|_| true,
                center,
                Self::HIVE_SEARCH_RADIUS,
                rocketmc_world::poi::Occupancy::Any,
            );
        let found = hive.filter(|pos| BeehiveBlockEntity::is_hive_at(&world, pos));
        self.set_hive_pos(found);
        found.is_some()
    }

    /// Vanilla `Bee.tryEnterHive`: store this bee inside its hive, playing
    /// `block.beehive.enter`, and remove the entity. Returns `false` when the
    /// hive is gone or full, in which case the bee keeps flying.
    ///
    /// `mob` is this bee; passed as the trait object that can write its NBT.
    pub fn try_enter_hive(&self, mob: &dyn Mob) -> bool {
        let entity = self.get_entity();
        let world = entity.world.load_full();
        let Some(hive_pos) = self.get_hive_pos() else {
            return false;
        };
        if !BeehiveBlockEntity::is_hive_at(&world, &hive_pos) {
            self.set_hive_pos(None);
            return false;
        }
        let Some(block_entity) = world.get_block_entity(&hive_pos) else {
            self.set_hive_pos(None);
            return false;
        };
        let Some(hive) = block_entity.as_any().downcast_ref::<BeehiveBlockEntity>() else {
            self.set_hive_pos(None);
            return false;
        };

        let mut bee_nbt = NbtCompound::new();
        mob.write_nbt(&mut bee_nbt);
        if !hive.try_enter_hive(&world, bee_nbt) {
            // Gone or full: forget this hive so the next refresh adopts another.
            self.set_hive_pos(None);
            return false;
        }
        entity.remove();
        true
    }
}

impl AgeableMob for BeeEntity {
    fn get_ageable_data(&self) -> &AgeableData {
        &self.ageable_data
    }
}

impl Animal for BeeEntity {
    fn is_food(&self, item_stack: &ItemStack) -> bool {
        item_stack.item.has_tag(&tag::Item::MINECRAFT_FLOWERS)
            || item_stack.item.has_tag(&tag::Item::MINECRAFT_BEE_FOOD)
    }
}

impl NeutralMob for BeeEntity {
    fn updates_anger_in_ai_step(&self) -> bool {
        true
    }

    fn get_neutral_data(&self) -> &NeutralData {
        &self.neutral_data
    }

    fn anger_end_time_data(&self) -> Option<rocketmc_data::tracked_data::TrackedData> {
        Some(rocketmc_data::tracked_data::bee::DATA_ANGER_END_TIME)
    }

    /// Bees calm down once the target is gone, unlike the other neutral mobs.
    fn stays_angry_with_target(&self) -> bool {
        false
    }
}

#[derive(Default)]
struct BeeLookControl(LookControl);

impl Control for BeeLookControl {}

impl LookControlTrait for BeeLookControl {
    fn tick(&mut self, mob: &dyn Mob) {
        if !is_angry(mob) {
            self.0.tick(mob);
        }
    }

    fn look_at_with_range(
        &mut self,
        x: f64,
        y: f64,
        z: f64,
        max_yaw_change: f32,
        max_pitch_change: f32,
    ) {
        self.0
            .look_at_with_range(x, y, z, max_yaw_change, max_pitch_change);
    }
}

impl Mob for BeeEntity {
    fn mob_is_flapping(&self) -> bool {
        let entity = self.get_entity();
        !entity.on_ground.load(Ordering::Relaxed)
            && entity.tick_count.load(Ordering::Relaxed) % TICKS_PER_FLAP == 0
    }

    /// Vanilla `Bee` steps silently.
    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {}

    fn omnidirectional_air_mover(&self) -> bool {
        true
    }

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn as_neutral(&self) -> Option<&dyn NeutralMob> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_bool("HasNectar", self.has_nectar());
        nbt.put_bool("HasStung", self.has_stung());
        nbt.put_int(
            "TicksSincePollination",
            self.ticks_without_nectar.load(Ordering::Relaxed),
        );
        nbt.put_int(
            "CannotEnterHiveTicks",
            self.cannot_enter_hive_ticks.load(Ordering::Relaxed),
        );
        nbt.put_int(
            "CropsGrownSincePollination",
            self.crops_grown_since_pollination.load(Ordering::Relaxed),
        );
        if let Some(hive_pos) = self.get_hive_pos() {
            nbt.put(
                "HivePos",
                NbtTag::IntArray(vec![hive_pos.0.x, hive_pos.0.y, hive_pos.0.z]),
            );
        }
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(nectar) = nbt.get_bool("HasNectar") {
            self.set_has_nectar(nectar);
        }
        if let Some(stung) = nbt.get_bool("HasStung") {
            self.set_has_stung(stung);
        }
        if let Some(ticks) = nbt.get_int("TicksSincePollination") {
            self.ticks_without_nectar.store(ticks, Ordering::Relaxed);
        }
        if let Some(cannot) = nbt.get_int("CannotEnterHiveTicks") {
            self.cannot_enter_hive_ticks
                .store(cannot, Ordering::Relaxed);
        }
        if let Some(crops) = nbt.get_int("CropsGrownSincePollination") {
            self.crops_grown_since_pollination
                .store(crops, Ordering::Relaxed);
        }
        if let Some(arr) = nbt.get_int_array("HivePos")
            && arr.len() == 3
        {
            self.set_hive_pos(Some(BlockPos::new(arr[0], arr[1], arr[2])));
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    /// Vanilla `Bee.doHurtTarget` after a successful sting: poison on Normal (10 s) and Hard (18 s),
    /// the bee loses its stinger, calms down and plays `sting`.
    fn on_attack(&self, target: &dyn EntityBase) {
        if let Some(living) = target.get_living_entity() {
            let world = self.get_entity().world.load();
            let seconds = match world.level_info.load().difficulty {
                rocketmc_util::Difficulty::Normal => 10,
                rocketmc_util::Difficulty::Hard => 18,
                _ => 0,
            };
            if seconds > 0 {
                living.add_effect(rocketmc_data::potion::Effect {
                    effect_type: &rocketmc_data::effect::StatusEffect::POISON,
                    duration: seconds * 20,
                    amplifier: 0,
                    ambient: false,
                    show_particles: true,
                    show_icon: true,
                    blend: false,
                });
            }
        }
        self.set_has_stung(true);
        NeutralMob::stop_being_angry(self);
        self.play_entity_sound(rocketmc_data::sound::Sound::EntityBeeSting, 1.0, 1.0);
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        if self.cannot_enter_hive_ticks.load(Ordering::Relaxed) > 0 {
            self.cannot_enter_hive_ticks.fetch_sub(1, Ordering::Relaxed);
        }

        // Keep looking for a home: bees without a hive adopt the closest one
        // every second, like vanilla's `hive` memory refresh.
        let entity = self.get_entity();
        if self.get_hive_pos().is_none()
            && entity.tick_count.load(Ordering::Relaxed) % 20 == 0
            && self.wants_to_enter_hive()
        {
            self.refresh_hive_pos();
        }
    }

    fn custom_server_ai_step(&self, _caller: &dyn EntityBase) {
        if self.has_stung() {
            let time = self.time_since_sting.fetch_add(1, Ordering::Relaxed) + 1;
            if time >= 1200 {
                self.mob_entity.living_entity.set_health(0.0);
            }
        }
        self.update_persistent_anger();
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if is_baby {
            entity.set_synced_data(rocketmc_data::tracked_data::bee::DATA_BABY_ID, true);
        }
        entity.set_synced_data(
            rocketmc_data::tracked_data::bee::DATA_FLAGS_ID,
            self.flags.load(Ordering::Relaxed) as i8,
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        self.animal_interact(player, item_stack)
    }
}

/// Vanilla `Bee.BeePollinateGoal`: hover over a nearby flower for 400+ ticks to collect nectar.
#[derive(Default)]
struct BeePollinateGoal {
    flower: Option<BlockPos>,
    cooldown: i32,
    pollinating_ticks: i32,
    successful_ticks: i32,
    last_sound_tick: i32,
}

impl BeePollinateGoal {
    const MIN_POLLINATION_TICKS: i32 = 400;
    const SEARCH_RANGE: i32 = 5;

    fn bee(mob: &dyn Mob) -> Option<&BeeEntity> {
        mob.cast_any().downcast_ref::<BeeEntity>()
    }

    fn is_flower(world: &crate::world::World, pos: &BlockPos) -> bool {
        world.get_block(pos).has_tag(&tag::Block::MINECRAFT_FLOWERS)
    }

    fn find_nearby_flower(bee: &BeeEntity) -> Option<BlockPos> {
        let entity = bee.get_entity();
        let world = entity.world.load();
        let center = entity.block_pos.load();
        let mut best: Option<(BlockPos, i32)> = None;
        for dx in -Self::SEARCH_RANGE..=Self::SEARCH_RANGE {
            for dy in -Self::SEARCH_RANGE..=Self::SEARCH_RANGE {
                for dz in -Self::SEARCH_RANGE..=Self::SEARCH_RANGE {
                    let pos = BlockPos::new(center.0.x + dx, center.0.y + dy, center.0.z + dz);
                    let dist = dx * dx + dy * dy + dz * dz;
                    if best.is_none_or(|(_, d)| dist < d) && Self::is_flower(&world, &pos) {
                        best = Some((pos, dist));
                    }
                }
            }
        }
        best.map(|(pos, _)| pos)
    }

    const fn long_enough(&self) -> bool {
        self.successful_ticks > Self::MIN_POLLINATION_TICKS
    }
}

impl Goal for BeePollinateGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(bee) = Self::bee(mob) else {
            return false;
        };
        if self.cooldown > 0 {
            self.cooldown -= 1;
            return false;
        }
        if bee.has_nectar() || is_angry(mob) || bee.get_entity().world.load().is_raining() {
            return false;
        }
        if mob.get_random().random_range(0.0..1.0f32) < 0.7 {
            return false;
        }
        if let Some(flower) = Self::find_nearby_flower(bee) {
            self.flower = Some(flower);
            let target = flower.to_centered_f64();
            let steered = bee.get_mob_entity().steered();
            steered.navigator().set_progress(NavigatorGoal::new(
                bee.get_entity().pos.load(),
                target,
                1.2,
            ));
            true
        } else {
            self.cooldown = mob.get_random().random_range(20..=60);
            false
        }
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        let Some(bee) = Self::bee(mob) else {
            return false;
        };
        let Some(flower) = self.flower else {
            return false;
        };
        if bee.get_entity().world.load().is_raining() || is_angry(mob) || bee.has_nectar() {
            return false;
        }
        if self.long_enough() {
            return mob.get_random().random_range(0.0..1.0f32) < 0.2;
        }
        if bee.get_entity().tick_count.load(Ordering::Relaxed) % 20 == 0
            && !Self::is_flower(&bee.get_entity().world.load(), &flower)
        {
            self.flower = None;
            return false;
        }
        true
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.pollinating_ticks = 0;
        self.successful_ticks = 0;
        self.last_sound_tick = 0;
        if let Some(bee) = Self::bee(mob) {
            bee.ticks_without_nectar.store(0, Ordering::Relaxed);
        }
    }

    fn stop(&mut self, mob: &dyn Mob) {
        if self.long_enough()
            && let Some(bee) = Self::bee(mob)
        {
            bee.set_has_nectar(true);
        }
        self.flower = None;
        self.cooldown = 200;
        mob.get_mob_entity().steered().navigator().stop();
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(bee) = Self::bee(mob) else {
            return;
        };
        let Some(flower) = self.flower else {
            return;
        };
        self.pollinating_ticks += 1;
        if self.pollinating_ticks > 600 {
            self.flower = None;
            return;
        }

        let pos = bee.get_entity().pos.load();
        let center = flower.to_centered_f64();
        let hover = rocketmc_util::math::vector3::Vector3::new(
            center.x,
            f64::from(flower.0.y) + 0.6,
            center.z,
        );
        if pos.squared_distance_to_vec(&hover) > 1.0 {
            let steered = bee.get_mob_entity().steered();
            let mut navigator = steered.navigator();
            if navigator.is_idle() {
                navigator.set_progress(NavigatorGoal::new(pos, hover, 1.2));
            }
        } else {
            self.successful_ticks += 1;
            if mob.get_random().random_range(0.0..1.0f32) < 0.05
                && self.successful_ticks > self.last_sound_tick + 60
            {
                self.last_sound_tick = self.successful_ticks;
                mob.play_entity_sound(rocketmc_data::sound::Sound::EntityBeePollinate, 1.0, 1.0);
            }
        }
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}
