use std::sync::{
    Arc, Weak,
    atomic::{AtomicI32, AtomicI64, Ordering},
};

use rand::RngExt;
use rocketmc_data::block_properties::{CopperGolemPose, CopperGolemStatueLikeProperties};
use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::{self, Taggable};
use rocketmc_data::{Block, BlockState};
use rocketmc_inventory::Inventory;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::codec::var_int::VarInt;
use rocketmc_util::math::{position::BlockPos, vector3::Vector3};
use rocketmc_world::world::BlockFlags;

use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        Controls, Goal, look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        swim::SwimGoal, wander_around::WanderAroundGoal,
    },
    custom_sound::CustomSound,
    mob::{Mob, MobEntity},
    player::Player,
};

pub const EQUIPMENT_SLOT_ANTENNA: EquipmentSlot = EquipmentSlot::SADDLE;
const MIN_WEATHERING_INTERVAL: i64 = 504_000;
const MAX_WEATHERING_INTERVAL: i64 = 552_000;
const STATUE_CHANCE_DENOMINATOR: u32 = 10_000;
const STATUE_CHANCE_NUMERATOR: u32 = 58;
const CHEST_SEARCH_HORIZONTAL: i32 = 32;
const CHEST_SEARCH_VERTICAL: i32 = 8;
const CHEST_INTERACTION_TICKS: i32 = 60;
const MAX_CHESTS_PER_SEARCH: usize = 10;
const SEARCH_RETRY_TICKS: i32 = 140;
const MAX_PICKUP_COUNT: u8 = 16;

#[must_use]
const fn should_become_statue(roll: u32) -> bool {
    roll < STATUE_CHANCE_NUMERATOR
}

#[must_use]
const fn next_weathering_age(game_age: i64, interval: i64) -> i64 {
    game_age + interval
}

#[must_use]
const fn chest_interaction_bedrock_sound(taking_item: bool, success: bool) -> &'static str {
    match (taking_item, success) {
        (true, true) => "mob.copper_golem.chest_interaction.take_item",
        (true, false) => "mob.copper_golem.chest_interaction.take_item_fail",
        (false, true) => "mob.copper_golem.chest_interaction.put_item",
        (false, false) => "mob.copper_golem.chest_interaction.put_item_fail",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum WeatherState {
    #[default]
    Unaffected = 0,
    Exposed = 1,
    Weathered = 2,
    Oxidized = 3,
}

impl WeatherState {
    #[must_use]
    pub const fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Exposed,
            2 => Self::Weathered,
            3 => Self::Oxidized,
            _ => Self::Unaffected,
        }
    }

    #[must_use]
    pub const fn id(self) -> i32 {
        self as i32
    }

    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Unaffected => Self::Exposed,
            Self::Exposed => Self::Weathered,
            Self::Weathered | Self::Oxidized => Self::Oxidized,
        }
    }

    #[must_use]
    pub const fn previous(self) -> Self {
        match self {
            Self::Oxidized => Self::Weathered,
            Self::Weathered => Self::Exposed,
            Self::Exposed | Self::Unaffected => Self::Unaffected,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum CopperGolemState {
    #[default]
    Idle = 0,
    GettingItem = 1,
    GettingNoItem = 2,
    DroppingItem = 3,
    DroppingNoItem = 4,
}

impl CopperGolemState {
    #[must_use]
    pub const fn from_id(id: i32) -> Self {
        match id {
            1 => Self::GettingItem,
            2 => Self::GettingNoItem,
            3 => Self::DroppingItem,
            4 => Self::DroppingNoItem,
            _ => Self::Idle,
        }
    }

    #[must_use]
    pub const fn id(self) -> i32 {
        self as i32
    }
}

fn squared_block_distance(position: BlockPos, other: BlockPos) -> i64 {
    let dx = i64::from(position.0.x - other.0.x);
    let dy = i64::from(position.0.y - other.0.y);
    let dz = i64::from(position.0.z - other.0.z);
    dx * dx + dy * dy + dz * dz
}

const fn within_chest_search_range(center: BlockPos, other: BlockPos) -> bool {
    (other.0.x - center.0.x).abs() <= CHEST_SEARCH_HORIZONTAL
        && (other.0.z - center.0.z).abs() <= CHEST_SEARCH_HORIZONTAL
        && (other.0.y - center.0.y).abs() <= CHEST_SEARCH_VERTICAL
}

fn transfer_stack_into_inventory(inventory: &dyn Inventory, held: &mut ItemStack) -> bool {
    if held.is_empty() {
        return false;
    }

    let mut moved_any = false;
    let inventory_limit = inventory.get_max_count_per_stack();
    for slot in 0..inventory.size() {
        if held.is_empty() {
            break;
        }
        let mut existing = inventory.get_stack(slot);
        if existing.is_empty() {
            let amount = held
                .item_count
                .min(held.get_max_stack_size())
                .min(inventory_limit);
            if amount == 0 {
                continue;
            }
            inventory.set_stack(slot, held.copy_with_count(amount));
            held.decrement(amount);
            moved_any = true;
        } else if existing.are_items_and_components_equal(held) {
            let capacity = existing.get_max_stack_size().min(inventory_limit);
            let amount = held
                .item_count
                .min(capacity.saturating_sub(existing.item_count));
            if amount == 0 {
                continue;
            }
            existing.increment(amount);
            inventory.set_stack(slot, existing);
            held.decrement(amount);
            moved_any = true;
        }
    }

    if held.is_empty() {
        held.clear();
    }
    if moved_any {
        inventory.mark_dirty();
    }
    moved_any
}

/// Chest-sorting AI used by Copper Golems. It only inspects already-loaded
/// block entities and visits at most ten chests in one search pass.
struct CopperGolemWorkGoal {
    golem: Weak<CopperGolemEntity>,
    target: Option<BlockPos>,
    visited: Vec<BlockPos>,
    interaction_ticks: i32,
    inventory: Option<Arc<dyn Inventory>>,
    opened: bool,
    taking_item: bool,
    retry_ticks: i32,
    finished: bool,
}

impl CopperGolemWorkGoal {
    fn new(golem: Weak<CopperGolemEntity>) -> Self {
        Self {
            golem,
            target: None,
            visited: Vec::new(),
            interaction_ticks: CHEST_INTERACTION_TICKS,
            inventory: None,
            opened: false,
            taking_item: true,
            retry_ticks: 0,
            finished: false,
        }
    }

    fn main_hand(golem: &CopperGolemEntity) -> ItemStack {
        golem
            .mob_entity
            .living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&EquipmentSlot::MAIN_HAND)
    }

    fn find_next_chest(&self, mob: &dyn Mob, taking_item: bool) -> Option<BlockPos> {
        let entity = mob.get_entity();
        let world = entity.world.load();
        let center = entity.block_pos.load();
        let mut positions = Vec::new();

        // Enumerate loaded block entities instead of probing coordinates: the
        // Copper Golem must not force-load chunks while searching for storage.
        for chunk in &world.block_entities {
            for position in chunk.value().keys() {
                if !within_chest_search_range(center, *position) || self.visited.contains(position)
                {
                    continue;
                }
                let block = world.get_block(position);
                let is_valid = if taking_item {
                    block.has_tag(&tag::Block::MINECRAFT_COPPER_CHESTS)
                } else {
                    block.has_tag(&tag::Block::C_CHESTS_WOODEN)
                };
                if is_valid {
                    positions.push(*position);
                }
            }
        }

        positions.sort_by_key(|position| squared_block_distance(center, *position));
        positions.into_iter().next()
    }

    fn set_active_state(&self) {
        if let Some(golem) = self.golem.upgrade() {
            golem.set_state(if self.taking_item {
                CopperGolemState::GettingItem
            } else {
                CopperGolemState::DroppingItem
            });
        }
    }

    fn close_inventory(&mut self) {
        if self.opened
            && let Some(inventory) = &self.inventory
        {
            inventory.on_close();
        }
        self.opened = false;
        self.inventory = None;
    }

    fn play_search_result(&self, success: bool, pos: Vector3<f64>) {
        let Some(golem) = self.golem.upgrade() else {
            return;
        };
        let entity = golem.get_entity();
        let world = entity.world.load();
        let sound = match (self.taking_item, success) {
            (true, true) => Sound::EntityCopperGolemNoItemGet,
            (true, false) => Sound::EntityCopperGolemNoItemNoGet,
            (false, true) => Sound::EntityCopperGolemItemDrop,
            (false, false) => Sound::EntityCopperGolemItemNoDrop,
        };
        if !entity.is_silent() {
            world.play_sound(sound, SoundCategory::Neutral, &pos);
            world.play_bedrock_level_sound(
                chest_interaction_bedrock_sound(self.taking_item, success),
                &pos,
                0,
            );
        }
    }

    fn finish(&mut self, mob: &dyn Mob, success: bool) {
        self.close_inventory();
        let entity = mob.get_entity();
        mob.get_mob_entity().steered().navigator().stop();
        self.play_search_result(success, entity.pos.load());
        if let Some(golem) = self.golem.upgrade() {
            golem.set_state(CopperGolemState::Idle);
        }
        self.target = None;
        self.finished = true;
    }

    fn select_next(&mut self, mob: &dyn Mob) -> bool {
        self.close_inventory();
        if self.visited.len() >= MAX_CHESTS_PER_SEARCH {
            self.play_search_result(false, mob.get_entity().pos.load());
            if let Some(golem) = self.golem.upgrade() {
                golem.set_state(if self.taking_item {
                    CopperGolemState::GettingNoItem
                } else {
                    CopperGolemState::DroppingNoItem
                });
            }
            self.retry_ticks = SEARCH_RETRY_TICKS;
            self.finished = true;
            self.target = None;
            return false;
        }

        self.target = self.find_next_chest(mob, self.taking_item);
        if self.target.is_some() {
            self.interaction_ticks = CHEST_INTERACTION_TICKS;
            self.set_active_state();
            true
        } else {
            self.play_search_result(false, mob.get_entity().pos.load());
            if let Some(golem) = self.golem.upgrade() {
                golem.set_state(if self.taking_item {
                    CopperGolemState::GettingNoItem
                } else {
                    CopperGolemState::DroppingNoItem
                });
            }
            self.retry_ticks = SEARCH_RETRY_TICKS;
            self.finished = true;
            false
        }
    }

    fn perform_transfer(&mut self, mob: &dyn Mob, inventory: &dyn Inventory) -> bool {
        let Some(golem) = self.golem.upgrade() else {
            return false;
        };
        if self.taking_item {
            for slot in 0..inventory.size() {
                let stack = inventory.get_stack(slot);
                if stack.is_empty() {
                    continue;
                }
                let amount = stack.item_count.min(MAX_PICKUP_COUNT);
                let picked_up = inventory.remove_stack_specific(slot, amount);
                if picked_up.is_empty() {
                    continue;
                }
                inventory.mark_dirty();
                golem
                    .mob_entity
                    .set_item_slot(&EquipmentSlot::MAIN_HAND, picked_up);
                self.finish(mob, true);
                return true;
            }
            false
        } else {
            let mut held = Self::main_hand(&golem);
            if held.is_empty() {
                return false;
            }
            if !transfer_stack_into_inventory(inventory, &mut held) {
                return false;
            }
            golem
                .mob_entity
                .set_item_slot(&EquipmentSlot::MAIN_HAND, held);
            self.finish(mob, true);
            true
        }
    }
}

impl Goal for CopperGolemWorkGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if self.retry_ticks > 0 {
            self.retry_ticks -= 1;
            return false;
        }
        if self.target.is_some() {
            return true;
        }
        self.visited.clear();
        self.finished = false;
        let Some(golem) = self.golem.upgrade() else {
            return false;
        };
        self.taking_item = Self::main_hand(&golem).is_empty();
        self.select_next(mob)
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        !self.finished && self.target.is_some()
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.set_active_state();
        if let Some(target) = self.target {
            let _ = mob.get_mob_entity().steered().navigator().move_to_pos(
                target,
                1.0,
                &mob.get_mob_entity().living_entity,
            );
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(target) = self.target else {
            self.finished = true;
            return;
        };
        let entity = mob.get_entity();
        let entity_pos = entity.pos.load();
        let target_center = Vector3::new(
            f64::from(target.0.x) + 0.5,
            f64::from(target.0.y) + 0.5,
            f64::from(target.0.z) + 0.5,
        );
        let dx = entity_pos.x - target_center.x;
        let dy = entity_pos.y - target_center.y;
        let dz = entity_pos.z - target_center.z;
        if dx * dx + dy * dy + dz * dz > 6.25 {
            let _ = mob.get_mob_entity().steered().navigator().move_to_pos(
                target,
                1.0,
                &mob.get_mob_entity().living_entity,
            );
            return;
        }

        mob.get_mob_entity().steered().navigator().stop();
        if self.inventory.is_none() {
            let world = entity.world.load();
            self.inventory = world
                .get_block_entity(&target)
                .and_then(crate::block::entities::BlockEntity::get_inventory);
            if let Some(inventory) = &self.inventory {
                inventory.on_open();
                self.opened = true;
            } else {
                self.visited.push(target);
                let _ = self.select_next(mob);
                return;
            }
        }

        if self.interaction_ticks > 0 {
            self.interaction_ticks -= 1;
            return;
        }
        let Some(inventory) = self.inventory.clone() else {
            return;
        };
        if self.perform_transfer(mob, inventory.as_ref()) {
            return;
        }

        self.visited.push(target);
        let _ = self.select_next(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.close_inventory();
        mob.get_mob_entity().steered().navigator().stop();
        if !self.finished
            && let Some(golem) = self.golem.upgrade()
        {
            golem.set_state(CopperGolemState::Idle);
        }
        self.target = None;
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK
    }
}

/// Represents a Copper Golem, a passive creation mob made of copper blocks and lightning rod.
///
/// Wiki: <https://minecraft.wiki/w/Copper_Golem>
pub struct CopperGolemEntity {
    pub mob_entity: MobEntity,
    pub weather_state: AtomicI32,
    pub state: AtomicI32,
    pub next_weathering_tick: AtomicI64,
}

impl CopperGolemEntity {
    fn become_statue(&self) {
        let entity = self.get_entity();
        let world = entity.world.load();
        let pos = entity.block_pos.load();
        let held = self
            .mob_entity
            .living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&EquipmentSlot::MAIN_HAND);
        if !held.is_empty() {
            self.mob_entity
                .set_item_slot(&EquipmentSlot::MAIN_HAND, ItemStack::EMPTY.clone());
            entity.spawn_at_location(held);
        }
        let block = &Block::OXIDIZED_COPPER_GOLEM_STATUE;

        let mut properties = CopperGolemStatueLikeProperties::default(block);
        properties.facing = entity.get_horizontal_facing();
        properties.copper_golem_pose = match self.get_random().random_range(0..4) {
            0 => CopperGolemPose::Standing,
            1 => CopperGolemPose::Sitting,
            2 => CopperGolemPose::Running,
            _ => CopperGolemPose::Star,
        };
        let waterlogged = world
            .get_fluid(&pos)
            .has_tag(&rocketmc_data::tag::Fluid::MINECRAFT_WATER);
        properties.waterlogged = waterlogged;
        world.set_block_state(&pos, properties.to_state_id(block), BlockFlags::NOTIFY_ALL);

        let block_entity = Arc::new(
            crate::block::entities::copper_golem_statue::CopperGolemStatueBlockEntity::new(pos),
        );
        if let Some(custom_name) = &**entity.custom_name.load() {
            *block_entity
                .custom_name
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some(custom_name.clone().get_text());
        }
        world.add_block_entity(block_entity);

        let sound_pos = entity.pos.load();
        if !entity.is_silent() {
            world.play_sound(
                Sound::EntityCopperGolemBecomeStatue,
                SoundCategory::Neutral,
                &sound_pos,
            );
            world.play_bedrock_level_sound("mob.copper_golem.becoming_statue", &sound_pos, 0);
        }
        entity.remove();
    }

    fn is_fully_in_air(&self) -> bool {
        let entity = self.get_entity();
        let world = entity.world.load();
        let bounding_box = entity.bounding_box.load();
        BlockPos::iterate(bounding_box.min_block_pos(), bounding_box.max_block_pos())
            .all(|position| world.get_block(&position).is_air())
    }

    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let golem = Self {
            mob_entity,
            weather_state: AtomicI32::new(WeatherState::Unaffected.id()),
            state: AtomicI32::new(CopperGolemState::Idle.id()),
            next_weathering_tick: AtomicI64::new(-1),
        };
        let mob_arc = Arc::new(golem);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(
                1,
                Box::new(CopperGolemWorkGoal::new(Arc::downgrade(&mob_arc))),
            );
            goal_selector.add_goal(2, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                3,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 6.0),
            );
            goal_selector.add_goal(4, Box::new(RandomLookAroundGoal::default()));
        };

        mob_arc
    }

    #[must_use]
    pub fn get_weather_state(&self) -> WeatherState {
        WeatherState::from_id(self.weather_state.load(Ordering::Relaxed))
    }

    pub fn set_weather_state(&self, state: WeatherState) {
        if self.get_weather_state() == state {
            return;
        }
        self.weather_state.store(state.id(), Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::copper_golem::WEATHER_STATE,
            VarInt(state.id()),
        );
    }

    #[must_use]
    pub fn get_state(&self) -> CopperGolemState {
        CopperGolemState::from_id(self.state.load(Ordering::Relaxed))
    }

    pub fn set_state(&self, state: CopperGolemState) {
        self.state.store(state.id(), Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::copper_golem::COPPER_GOLEM_STATE,
            VarInt(state.id()),
        );
    }

    #[must_use]
    pub fn step_sound(&self) -> Sound {
        match self.get_weather_state() {
            WeatherState::Unaffected | WeatherState::Exposed => Sound::EntityCopperGolemStep,
            WeatherState::Weathered => Sound::EntityCopperGolemWeatheredStep,
            WeatherState::Oxidized => Sound::EntityCopperGolemOxidizedStep,
        }
    }
}

impl CustomSound for CopperGolemEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        Some(match self.get_weather_state() {
            WeatherState::Unaffected | WeatherState::Exposed => Sound::EntityCopperGolemHurt,
            WeatherState::Weathered => Sound::EntityCopperGolemWeatheredHurt,
            WeatherState::Oxidized => Sound::EntityCopperGolemOxidizedHurt,
        })
    }

    fn death_sound(&self) -> Option<Sound> {
        Some(match self.get_weather_state() {
            WeatherState::Unaffected | WeatherState::Exposed => Sound::EntityCopperGolemDeath,
            WeatherState::Weathered => Sound::EntityCopperGolemWeatheredDeath,
            WeatherState::Oxidized => Sound::EntityCopperGolemOxidizedDeath,
        })
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some(match self.get_weather_state() {
            WeatherState::Unaffected | WeatherState::Exposed => "mob.copper_golem.death",
            WeatherState::Weathered => "mob.copper_golem.weathered.death",
            WeatherState::Oxidized => "mob.copper_golem.oxidized.death",
        })
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some(match self.get_weather_state() {
            WeatherState::Unaffected | WeatherState::Exposed => "mob.copper_golem.hurt",
            WeatherState::Weathered => "mob.copper_golem.weathered.hurt",
            WeatherState::Oxidized => "mob.copper_golem.oxidized.hurt",
        })
    }
}

impl Mob for CopperGolemEntity {
    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let entity = self.get_entity();
        let world = entity.world.load();
        let game_age = world.get_world_age();
        let next = self.next_weathering_tick.load(Ordering::Relaxed);

        // -2 is the vanilla waxed sentinel; -1 means the initial interval has not been set.
        if next == -2 {
            return;
        }
        if self.get_weather_state() == WeatherState::Oxidized {
            if self.is_fully_in_air()
                && should_become_statue(
                    self.get_random().random_range(0..STATUE_CHANCE_DENOMINATOR),
                )
            {
                self.become_statue();
            }
            return;
        }
        if next < 0 {
            let interval = self
                .get_random()
                .random_range(MIN_WEATHERING_INTERVAL..=MAX_WEATHERING_INTERVAL);
            self.next_weathering_tick
                .store(next_weathering_age(game_age, interval), Ordering::Relaxed);
            return;
        }
        if game_age < next {
            return;
        }

        let current = self.get_weather_state();
        let updated = current.next();
        self.set_weather_state(updated);
        if updated == WeatherState::Oxidized {
            self.next_weathering_tick.store(-1, Ordering::Relaxed);
        } else {
            let interval = self
                .get_random()
                .random_range(MIN_WEATHERING_INTERVAL..=MAX_WEATHERING_INTERVAL);
            self.next_weathering_tick
                .store(next_weathering_age(game_age, interval), Ordering::Relaxed);
        }
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(self.step_sound(), 1.0, 1.0);
        let bedrock_sound = match self.get_weather_state() {
            WeatherState::Unaffected | WeatherState::Exposed => "mob.copper_golem.step",
            WeatherState::Weathered => "mob.copper_golem.weathered.step",
            WeatherState::Oxidized => "mob.copper_golem.oxidized.step",
        };
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity
                .world
                .load()
                .play_bedrock_level_sound(bedrock_sound, &entity.pos.load(), 0);
        }
    }

    fn as_custom_sound(&self) -> Option<&dyn crate::entity::custom_sound::CustomSound> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_long(
            "next_weather_age",
            self.next_weathering_tick.load(Ordering::Relaxed),
        );
        nbt.put_int("weather_state", self.get_weather_state().id());
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(next) = nbt.get_long("next_weather_age") {
            self.next_weathering_tick.store(next, Ordering::Relaxed);
        }
        if let Some(state) = nbt.get_int("weather_state") {
            self.set_weather_state(WeatherState::from_id(state));
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    // Chest searching touches loaded block entities within the vanilla search
    // volume; keep the island bound conservative until the full tick is audited.
    fn player_tick_range(&self) -> f64 {
        f64::from(CHEST_SEARCH_HORIZONTAL)
    }

    fn additional_tick_movement(&self) -> f64 {
        1.0
    }

    // The current loaded-block-entity iterator is world-wide, even though
    // candidates are filtered to the local chest-search volume. Keep the tick
    // globally serialized until this becomes a spatial block-entity query.
    fn has_global_tick_reach(&self) -> bool {
        true
    }

    fn mob_on_lightning_strike(
        &self,
        caller: &dyn EntityBase,
        lightning: &crate::entity::lightning::LightningBoltEntity,
    ) {
        self.set_weather_state(WeatherState::Unaffected);
        self.next_weathering_tick.store(-1, Ordering::Relaxed);
        self.mob_entity
            .living_entity
            .on_lightning_strike(caller, lightning);
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::copper_golem::WEATHER_STATE,
            VarInt(self.get_weather_state().id()),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::copper_golem::COPPER_GOLEM_STATE,
            VarInt(self.get_state().id()),
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        let entity = self.get_entity();
        let world = entity.world.load();

        // An empty hand retrieves the item being carried by the Copper Golem.
        if item_stack.is_empty() {
            let held = self
                .mob_entity
                .living_entity
                .entity_equipment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&EquipmentSlot::MAIN_HAND);
            if !held.is_empty() {
                self.mob_entity
                    .set_item_slot(&EquipmentSlot::MAIN_HAND, ItemStack::EMPTY.clone());
                entity.spawn_at_location(held);
                let pos = entity.pos.load();
                if !entity.is_silent() {
                    world.play_sound(
                        Sound::EntityCopperGolemItemDrop,
                        SoundCategory::Neutral,
                        &pos,
                    );
                    world.play_bedrock_level_sound(
                        "mob.copper_golem.chest_interaction.put_item",
                        &pos,
                        0,
                    );
                }
                return true;
            }
        }

        // Honeycomb waxing
        if item_stack.item.id == Item::HONEYCOMB.id
            && self.next_weathering_tick.load(Ordering::Relaxed) != -2
        {
            self.next_weathering_tick.store(-2, Ordering::Relaxed);
            item_stack.decrement_unless_creative(player.gamemode.load(), 1);
            let pos = entity.pos.load();
            world.play_sound(Sound::ItemHoneycombWaxOn, SoundCategory::Blocks, &pos);
            if !entity.is_silent() {
                world.play_bedrock_level_sound("wax.on", &pos, 0);
            }
            return true;
        }

        // Axe scraping
        if item_stack.item.has_tag(&tag::Item::MINECRAFT_AXES) {
            let current_next = self.next_weathering_tick.load(Ordering::Relaxed);
            if current_next == -2 {
                let interval = self
                    .get_random()
                    .random_range(MIN_WEATHERING_INTERVAL..=MAX_WEATHERING_INTERVAL);
                self.next_weathering_tick.store(
                    next_weathering_age(world.get_world_age(), interval),
                    Ordering::Relaxed,
                );
                let _ = item_stack.damage_item(1);
                let pos = entity.pos.load();
                world.play_sound(Sound::ItemAxeWaxOff, SoundCategory::Blocks, &pos);
                if !entity.is_silent() {
                    world.play_bedrock_level_sound("wax.off", &pos, 0);
                }
                world.spawn_particle(
                    pos,
                    rocketmc_util::math::vector3::Vector3::new(0.2, 0.2, 0.2),
                    0.01,
                    8,
                    Particle::Scrape,
                );
                return true;
            }

            let weather_state = self.get_weather_state();
            if weather_state != WeatherState::Unaffected {
                self.set_weather_state(weather_state.previous());
                let interval = self
                    .get_random()
                    .random_range(MIN_WEATHERING_INTERVAL..=MAX_WEATHERING_INTERVAL);
                self.next_weathering_tick.store(
                    next_weathering_age(world.get_world_age(), interval),
                    Ordering::Relaxed,
                );
                let _ = item_stack.damage_item(1);
                let pos = entity.pos.load();
                world.play_sound(Sound::ItemAxeScrape, SoundCategory::Blocks, &pos);
                if !entity.is_silent() {
                    world.play_bedrock_level_sound("wax.off", &pos, 0);
                }
                world.spawn_particle(
                    pos,
                    rocketmc_util::math::vector3::Vector3::new(0.2, 0.2, 0.2),
                    0.01,
                    8,
                    Particle::Scrape,
                );
                return true;
            }
        }

        false
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BlockPos, MAX_WEATHERING_INTERVAL, MIN_WEATHERING_INTERVAL, WeatherState,
        chest_interaction_bedrock_sound, next_weathering_age, should_become_statue,
        within_chest_search_range,
    };

    #[test]
    fn copper_golem_weathering_interval_matches_vanilla_window() {
        assert_eq!(
            next_weathering_age(10_000, MIN_WEATHERING_INTERVAL),
            514_000
        );
        assert_eq!(
            next_weathering_age(10_000, MAX_WEATHERING_INTERVAL),
            562_000
        );
    }

    #[test]
    fn copper_golem_weathering_stops_at_oxidized_state() {
        assert_eq!(WeatherState::Unaffected.next(), WeatherState::Exposed);
        assert_eq!(WeatherState::Exposed.next(), WeatherState::Weathered);
        assert_eq!(WeatherState::Weathered.next(), WeatherState::Oxidized);
        assert_eq!(WeatherState::Oxidized.next(), WeatherState::Oxidized);
    }

    #[test]
    fn copper_golem_axe_scrape_reverses_one_weather_stage() {
        assert_eq!(WeatherState::Oxidized.previous(), WeatherState::Weathered);
        assert_eq!(WeatherState::Weathered.previous(), WeatherState::Exposed);
        assert_eq!(WeatherState::Exposed.previous(), WeatherState::Unaffected);
    }
    #[test]
    fn copper_golem_statue_roll_uses_the_vanilla_point_fifty_eight_percent_threshold() {
        assert!(should_become_statue(0));
        assert!(should_become_statue(57));
        assert!(!should_become_statue(58));
        assert!(!should_become_statue(9_999));
    }

    #[test]
    fn copper_golem_chest_interaction_selects_documented_bedrock_events() {
        assert_eq!(
            chest_interaction_bedrock_sound(true, true),
            "mob.copper_golem.chest_interaction.take_item",
        );
        assert_eq!(
            chest_interaction_bedrock_sound(true, false),
            "mob.copper_golem.chest_interaction.take_item_fail",
        );
        assert_eq!(
            chest_interaction_bedrock_sound(false, true),
            "mob.copper_golem.chest_interaction.put_item",
        );
        assert_eq!(
            chest_interaction_bedrock_sound(false, false),
            "mob.copper_golem.chest_interaction.put_item_fail",
        );
    }

    #[test]
    fn copper_golem_chest_search_obeys_horizontal_and_vertical_limits() {
        let center = BlockPos::new(0, 64, 0);
        assert!(within_chest_search_range(
            center,
            BlockPos::new(32, 72, -32)
        ));
        assert!(!within_chest_search_range(center, BlockPos::new(33, 64, 0)));
        assert!(!within_chest_search_range(center, BlockPos::new(0, 73, 0)));
    }
}
