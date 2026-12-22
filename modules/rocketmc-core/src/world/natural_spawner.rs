use crate::block::PathComputationType;
use crate::entity::EntityBase;
use crate::entity::mob::spawn::finalize_spawn;
use crate::entity::r#type::{check_spawn_rules, from_type};
use crate::world::World;
use arc_swap::ArcSwap;
use crossbeam::atomic::AtomicCell;
use dashmap::DashMap;
use rand::seq::IndexedRandom;
use rand::{RngExt, rng};
use rocketmc_data::biome::Spawner;
use rocketmc_data::block_properties::CampfireLikeProperties;
use rocketmc_data::chunk::Biome;
use rocketmc_data::dimension::Dimension;
use rocketmc_data::entity::{EntityType, MobCategory, SpawnLocation};
use rocketmc_data::fluid::Fluid;
use rocketmc_data::structures::SpawnEntry;
use rocketmc_data::tag::Block::{
    MINECRAFT_BUTTONS, MINECRAFT_PRESSURE_PLATES, MINECRAFT_PREVENT_MOB_SPAWNING_INSIDE,
};
use rocketmc_data::tag::EntityType::MINECRAFT_UNDEAD;
use rocketmc_data::tag::Fluid::{MINECRAFT_LAVA, MINECRAFT_WATER};
use rocketmc_data::tag::Taggable;
use rocketmc_data::tag::WorldgenBiome::MINECRAFT_REDUCE_WATER_AMBIENT_SPAWNS;
use rocketmc_data::{Block, BlockDirection, BlockState, SpawnFloorPredicate};
use rocketmc_util::GameMode;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector2::Vector2;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_util::math::{get_section_cord, java_string_hash};
use rocketmc_util::random::legacy_rand::LegacyRand;
use rocketmc_util::random::worldgen_random::WorldgenRandom;
use rocketmc_util::random::xoroshiro128::Xoroshiro;
use rocketmc_util::random::{RandomGenerator, RandomImpl, get_seed};
use rocketmc_world::chunk::{ChunkData, ChunkHeightmapType};
use rocketmc_world::generation::generator::structure_finder::structure_spawn_list_at;
use rocketmc_world::generation::proto_chunk::GenerationCache;
use rocketmc_world::world::BlockAccessor;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
use uuid::Uuid;

const MAGIC_NUMBER: i32 = 17 * 17;

pub struct MobCounts([AtomicI32; 8]);

impl Default for MobCounts {
    fn default() -> Self {
        Self(std::array::from_fn(|_| AtomicI32::new(0)))
    }
}

impl fmt::Debug for MobCounts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|a| a.load(Relaxed)))
            .finish()
    }
}

impl Clone for MobCounts {
    fn clone(&self) -> Self {
        Self(std::array::from_fn(|i| {
            AtomicI32::new(self.0[i].load(Relaxed))
        }))
    }
}

impl MobCounts {
    #[inline]
    pub fn add(&self, category: &'static MobCategory) {
        self.0[category.id].fetch_add(1, Relaxed);
    }

    #[inline]
    pub fn remove(&self, category: &'static MobCategory) {
        self.0[category.id].fetch_sub(1, Relaxed);
    }

    #[inline]
    pub fn can_spawn(&self, category: &'static MobCategory) -> bool {
        self.0[category.id].load(Relaxed) < category.max
    }
}

#[derive(Clone, Copy)]
struct ActiveSpawnPlayer {
    entity_id: i32,
    chunk_pos: Vector2<i32>,
    pos: Vector3<f64>,
}

pub struct LocalMobCapCalculator {
    player_mob_counts: DashMap<i32, MobCounts>,
    players_near_chunk: DashMap<Vector2<i32>, Arc<[i32]>>,
    active_players: Option<Arc<[ActiveSpawnPlayer]>>,
}

impl Clone for LocalMobCapCalculator {
    fn clone(&self) -> Self {
        let player_mob_counts = DashMap::new();
        for r in &self.player_mob_counts {
            player_mob_counts.insert(*r.key(), r.value().clone());
        }
        let players_near_chunk = DashMap::new();
        for r in &self.players_near_chunk {
            players_near_chunk.insert(*r.key(), r.value().clone());
        }
        Self {
            player_mob_counts,
            players_near_chunk,
            active_players: self.active_players.clone(),
        }
    }
}

impl Default for LocalMobCapCalculator {
    fn default() -> Self {
        Self {
            player_mob_counts: DashMap::new(),
            players_near_chunk: DashMap::new(),
            active_players: None,
        }
    }
}

impl fmt::Debug for LocalMobCapCalculator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalMobCapCalculator")
            .field("world", &"<skipped>")
            .finish()
    }
}

impl LocalMobCapCalculator {
    fn for_world(world: &World) -> Self {
        let players = world.players.load();
        let mut active = Vec::with_capacity(players.len());
        for player in players.iter() {
            if player.gamemode.load() == GameMode::Spectator {
                continue;
            }
            let entity = player.get_entity();
            active.push(ActiveSpawnPlayer {
                entity_id: player.entity_id(),
                chunk_pos: entity.chunk_pos.load(),
                pos: entity.pos.load(),
            });
        }
        Self {
            player_mob_counts: DashMap::new(),
            players_near_chunk: DashMap::new(),
            active_players: Some(active.into()),
        }
    }

    const fn calc_distance(chunk_pos: Vector2<i32>, player_pos: &Vector3<f64>) -> f64 {
        let dx = ((chunk_pos.x << 4) + 8) as f64 - player_pos.x;
        let dy = ((chunk_pos.y << 4) + 8) as f64 - player_pos.z;
        dx * dx + dy * dy
    }

    fn nearest_player_distance_sq(&self, world: &World, x: f64, y: f64, z: f64) -> Option<f64> {
        let mut min_dst_sq = f64::MAX;
        let mut found = false;
        if let Some(active_players) = &self.active_players {
            for p in active_players.iter() {
                let dx = x - p.pos.x;
                let dy = y - p.pos.y;
                let dz = z - p.pos.z;
                let dist_sq = dx * dx + dy * dy + dz * dz;
                if dist_sq < min_dst_sq {
                    min_dst_sq = dist_sq;
                    found = true;
                }
            }
        } else {
            let players = world.players.load();
            for player in players.iter() {
                if player.gamemode.load() != GameMode::Spectator {
                    let ppos = player.position();
                    let dx = x - ppos.x;
                    let dy = y - ppos.y;
                    let dz = z - ppos.z;
                    let dist_sq = dx * dx + dy * dy + dz * dz;
                    if dist_sq < min_dst_sq {
                        min_dst_sq = dist_sq;
                        found = true;
                    }
                }
            }
        }
        found.then_some(min_dst_sq)
    }

    fn get_players_near(&self, world: &World, chunk_pos: Vector2<i32>) -> Arc<[i32]> {
        if let Some(players) = self.players_near_chunk.get(&chunk_pos) {
            return players.value().clone();
        }

        let mut players = Vec::new();
        if let Some(active_players) = &self.active_players {
            for p in active_players.iter() {
                if (chunk_pos.x - p.chunk_pos.x).abs() <= 9
                    && (chunk_pos.y - p.chunk_pos.y).abs() <= 9
                    && Self::calc_distance(chunk_pos, &p.pos) < 16384.0
                {
                    players.push(p.entity_id);
                }
            }
        } else {
            for player in world.players.load().iter() {
                if player.gamemode.load() == GameMode::Spectator {
                    continue;
                }
                if Self::calc_distance(chunk_pos, &player.position()) < 16384.0 {
                    players.push(player.entity_id());
                }
            }
        }
        let players: Arc<[i32]> = players.into();
        self.players_near_chunk.insert(chunk_pos, players.clone());
        players
    }

    pub fn add_mob(&self, chunk_pos: Vector2<i32>, world: &World, category: &'static MobCategory) {
        let players = self.get_players_near(world, chunk_pos);
        for &player in players.iter() {
            self.player_mob_counts
                .entry(player)
                .or_default()
                .add(category);
        }
    }

    pub fn remove_mob(
        &self,
        chunk_pos: Vector2<i32>,
        world: &World,
        category: &'static MobCategory,
    ) {
        let players = self.get_players_near(world, chunk_pos);
        for &player in players.iter() {
            if let Some(count) = self.player_mob_counts.get(&player) {
                count.remove(category);
            }
        }
    }

    pub fn can_spawn(
        &self,
        category: &'static MobCategory,
        world: &World,
        chunk_pos: Vector2<i32>,
    ) -> bool {
        let players = self.get_players_near(world, chunk_pos);
        for &player in players.iter() {
            if let Some(count) = self.player_mob_counts.get(&player) {
                if count.can_spawn(category) {
                    return true;
                }
            } else {
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone)]
struct PointCharge(BlockPos, f64);

impl PointCharge {
    /// Change in spawn potential this charge adds at `pos`.
    ///
    /// Widen before subtracting, like vanilla's `Vec3i.distSqr` does with `i2d`;
    /// multiplying in `i32` overflows past ~46341 blocks before any cast runs.
    fn get_potential_change(&self, pos: &BlockPos) -> f64 {
        let dx = self.0.0.x as f64 - pos.0.x as f64;
        let dy = self.0.0.y as f64 - pos.0.y as f64;
        let dz = self.0.0.z as f64 - pos.0.z as f64;
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if dist_sq == 0.0 {
            f64::INFINITY
        } else {
            self.1 / dist_sq.sqrt()
        }
    }
}

#[derive(Default, Debug)]
struct PotentialCalculator(std::sync::Mutex<Vec<PointCharge>>);

impl Clone for PotentialCalculator {
    fn clone(&self) -> Self {
        Self(std::sync::Mutex::new(
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        ))
    }
}

impl PotentialCalculator {
    pub fn add_charge(&self, pos: &BlockPos, charge: f64) {
        if charge != 0.0 {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(PointCharge(*pos, charge));
        }
    }

    pub fn remove_charge(&self, pos: &BlockPos, charge: f64) {
        if charge != 0.0 {
            let mut charges = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(idx) = charges.iter().position(|c| c.0 == *pos && c.1 == charge) {
                charges.swap_remove(idx);
            }
        }
    }

    pub fn get_potential_energy_change(&self, pos: &BlockPos, charge: f64) -> f64 {
        if charge == 0.0 {
            return 0.0;
        }
        let mut sum: f64 = 0.0;
        let charges = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for i in charges.iter() {
            sum += i.get_potential_change(pos);
        }
        sum * charge
    }
}

pub struct SpawnState {
    spawnable_chunk_count: i32,
    pub mob_category_counts: MobCounts,
    spawn_potential: PotentialCalculator,
    local_mob_cap_calculator: LocalMobCapCalculator,
    last_checked: AtomicCell<Option<(BlockPos, &'static EntityType, f64)>>,
}

impl Clone for SpawnState {
    fn clone(&self) -> Self {
        Self {
            spawnable_chunk_count: self.spawnable_chunk_count,
            mob_category_counts: self.mob_category_counts.clone(),
            spawn_potential: self.spawn_potential.clone(),
            local_mob_cap_calculator: self.local_mob_cap_calculator.clone(),
            last_checked: AtomicCell::new(self.last_checked.load()),
        }
    }
}

impl fmt::Debug for SpawnState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpawnState")
            .field("spawnable_chunk_count", &self.spawnable_chunk_count)
            .field("mob_category_counts", &self.mob_category_counts)
            .field("spawn_potential", &self.spawn_potential)
            .field("local_mob_cap_calculator", &self.local_mob_cap_calculator)
            .field("last_checked", &self.last_checked)
            .finish()
    }
}

impl SpawnState {
    #[must_use]
    pub fn empty() -> Self {
        Self {
            spawnable_chunk_count: 0,
            mob_category_counts: MobCounts::default(),
            spawn_potential: PotentialCalculator::default(),
            local_mob_cap_calculator: LocalMobCapCalculator::default(),
            last_checked: AtomicCell::new(None),
        }
    }

    pub const fn set_spawnable_chunk_count(&mut self, count: i32) {
        self.spawnable_chunk_count = count;
    }

    pub fn add_entity(&self, world: &World, entity: &dyn EntityBase) {
        if let Some(mob) = entity.get_mob()
            && (mob.get_mob_entity().persistence_required.load(Relaxed)
                || mob.requires_custom_persistence())
        {
            return;
        }
        let base_entity = entity.get_entity();
        let entity_type = base_entity.entity_type;
        if entity_type.category == &MobCategory::MISC {
            return;
        }
        let entity_pos = base_entity.block_pos.load();
        let biome = base_entity.current_biome.load();
        if let Some(cost) = biome.spawn_costs.get(entity_type.resource_name) {
            self.spawn_potential.add_charge(&entity_pos, cost.charge);
        }
        if entity.get_mob().is_some() || entity_type.mob {
            self.local_mob_cap_calculator.add_mob(
                base_entity.chunk_pos.load(),
                world,
                entity_type.category,
            );
        }
        self.mob_category_counts.add(entity_type.category);
    }

    pub fn remove_entity(&self, world: &World, entity: &dyn EntityBase) {
        if let Some(mob) = entity.get_mob()
            && (mob.get_mob_entity().persistence_required.load(Relaxed)
                || mob.requires_custom_persistence())
        {
            return;
        }
        let base_entity = entity.get_entity();
        let entity_type = base_entity.entity_type;
        if entity_type.category == &MobCategory::MISC {
            return;
        }
        let entity_pos = base_entity.block_pos.load();
        let biome = base_entity.current_biome.load();
        if let Some(cost) = biome.spawn_costs.get(entity_type.resource_name) {
            self.spawn_potential.remove_charge(&entity_pos, cost.charge);
        }
        if entity.get_mob().is_some() || entity_type.mob {
            self.local_mob_cap_calculator.remove_mob(
                base_entity.chunk_pos.load(),
                world,
                entity_type.category,
            );
        }
        self.mob_category_counts.remove(entity_type.category);
    }

    pub fn new(
        chunk_count: i32,
        entities: &ArcSwap<Vec<Arc<dyn EntityBase>>>,
        world: &World,
    ) -> Self {
        let potential = PotentialCalculator::default();
        let local_mob_cap = LocalMobCapCalculator::for_world(world);
        let counter = MobCounts::default();
        let active_chunks = world
            .active_chunks
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        for entity in entities.load().iter() {
            if let Some(mob) = entity.get_mob()
                && (mob.get_mob_entity().persistence_required.load(Relaxed)
                    || mob.requires_custom_persistence())
            {
                continue;
            }
            let base_entity = entity.get_entity();
            let entity_type = base_entity.entity_type;
            if entity_type.category == &MobCategory::MISC {
                continue;
            }
            let chunk_pos = base_entity.chunk_pos.load();
            if !active_chunks.contains(&chunk_pos) {
                continue;
            }
            let entity_pos = base_entity.block_pos.load();
            let biome = base_entity.current_biome.load();
            if let Some(cost) = biome.spawn_costs.get(entity_type.resource_name) {
                potential.add_charge(&entity_pos, cost.charge);
            }
            if entity.get_mob().is_some() || entity_type.mob {
                local_mob_cap.add_mob(chunk_pos, world, entity_type.category);
            }
            counter.add(entity_type.category);
        }
        Self {
            spawnable_chunk_count: chunk_count,
            mob_category_counts: counter,
            spawn_potential: potential,
            local_mob_cap_calculator: local_mob_cap,
            last_checked: AtomicCell::new(None),
        }
    }

    #[inline]
    pub fn can_spawn_for_category_global(&self, category: &'static MobCategory) -> bool {
        self.mob_category_counts.0[category.id].load(Relaxed)
            < category.max * self.spawnable_chunk_count / MAGIC_NUMBER
    }

    pub fn can_spawn_for_category_local(
        &self,
        world: &Arc<World>,
        category: &'static MobCategory,
        chunk_pos: Vector2<i32>,
    ) -> bool {
        self.local_mob_cap_calculator
            .can_spawn(category, world, chunk_pos)
    }

    pub fn can_spawn(
        &self,
        entity_type: &'static EntityType,
        pos: &BlockPos,
        world: &Arc<World>,
    ) -> bool {
        let biome = world.level.get_rough_biome(pos);
        biome
            .spawn_costs
            .get(entity_type.resource_name)
            .map_or_else(
                || {
                    self.last_checked.store(Some((*pos, entity_type, 0.0)));
                    true
                },
                |cost| {
                    self.last_checked
                        .store(Some((*pos, entity_type, cost.charge)));
                    self.spawn_potential
                        .get_potential_energy_change(pos, cost.charge)
                        <= cost.energy_budget
                },
            )
    }

    /// Vanilla `SpawnState.afterSpawn`: immediate accounting for one naturally
    /// spawned mob, so later spawns of the same batch see its charge and the
    /// mob caps include it.
    ///
    /// The natural spawner adds its mobs through
    /// [`crate::world::World::spawn_natural_entities`], which skips
    /// [`Self::add_entity`] — this is the only place a natural spawn is
    /// counted, so nothing is added twice. Like `add_entity`, persistent and
    /// misc mobs are skipped: they never count toward the caps, matching the
    /// per-tick recount and [`Self::remove_entity`].
    pub fn after_spawn(&self, world: &Arc<World>, entity: &Arc<dyn EntityBase>, pos: &BlockPos) {
        if let Some(mob) = entity.get_mob()
            && (mob.get_mob_entity().persistence_required.load(Relaxed)
                || mob.requires_custom_persistence())
        {
            return;
        }
        let base_entity = entity.get_entity();
        let entity_type = base_entity.entity_type;
        if entity_type.category == &MobCategory::MISC {
            return;
        }

        let charge = if let Some((l_pos, l_type, l_charge)) = self.last_checked.load()
            && l_pos.eq(pos)
            && l_type == entity_type
        {
            l_charge
        } else {
            let biome = world.level.get_rough_biome(pos);
            biome
                .spawn_costs
                .get(entity_type.resource_name)
                .map_or(0.0, |cost| cost.charge)
        };

        self.spawn_potential.add_charge(pos, charge);
        self.mob_category_counts.add(entity_type.category);
        self.local_mob_cap_calculator.add_mob(
            Vector2::<i32>::new(get_section_cord(pos.0.x), get_section_cord(pos.0.z)),
            world,
            entity_type.category,
        );
    }
}

#[must_use]
pub fn get_filtered_spawning_categories(
    state: &SpawnState,
    spawn_friendlies: bool,
    spawn_enemies: bool,
    spawn_passives: bool,
) -> Vec<&'static MobCategory> {
    let mut ret = Vec::with_capacity(MobCategory::SPAWNING_CATEGORIES.len());
    for category in MobCategory::SPAWNING_CATEGORIES {
        let is_type_allowed = if category.is_friendly {
            spawn_friendlies
        } else {
            spawn_enemies
        };

        if !is_type_allowed {
            continue;
        }

        if category.is_persistent && !spawn_passives {
            continue;
        }

        if state.can_spawn_for_category_global(category) {
            ret.push(category);
        }
    }
    ret
}

pub fn spawn_for_chunk(
    world: &Arc<World>,
    chunk_pos: Vector2<i32>,
    chunk: &Arc<ChunkData>,
    spawn_state: &SpawnState,
    spawn_list: &Vec<&'static MobCategory>,
    is_thundering: bool,
) -> Vec<Arc<dyn EntityBase>> {
    let mut entities = Vec::new();
    for category in spawn_list {
        if spawn_state.can_spawn_for_category_local(world, category, chunk_pos) {
            let random_pos = get_random_pos_within(world.min_y, &chunk_pos, chunk);
            if random_pos.0.y > world.min_y {
                entities.extend(spawn_category_for_position(
                    category,
                    world,
                    random_pos,
                    &chunk_pos,
                    spawn_state,
                    is_thundering,
                ));
            }
        }
    }
    entities
}

pub fn get_random_pos_within(
    min_y: i32,
    chunk_pos: &Vector2<i32>,
    chunk: &Arc<ChunkData>,
) -> BlockPos {
    let mut rng = Xoroshiro::from_seed(get_seed());

    let x = (chunk_pos.x << 4) + rng.next_bounded_i32(16);
    let z = (chunk_pos.y << 4) + rng.next_bounded_i32(16);
    let temp_y = chunk
        .heightmap
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(ChunkHeightmapType::WorldSurface, x, z, chunk.section.min_y)
        + 1;
    let y = rng.next_inbetween_i32(min_y, temp_y);
    BlockPos::new(x, y, z)
}

/// Cache-aware evaluation of the creature-category spawn rules used while a
/// chunk is still being generated.
///
/// During the world-generation `Spawn` stage the center chunk is not visible
/// through the live `World` yet (chunks are only published once they reach the
/// `Full` stage), so block, light and biome queries must be answered from the
/// generation cache instead. This mirrors the creature-list branches of
/// [`crate::entity::r#type::check_spawn_rules`].
fn check_worldgen_spawn_rules(
    world: &World,
    cache: &dyn GenerationCache,
    entity_type: &'static EntityType,
    pos: &BlockPos,
    random: &mut impl RandomImpl,
) -> bool {
    let id = entity_type.id;

    // `is_bright_enough_to_spawn` against cache light data:
    // `max(skyLight - skyDarken, blockLight) > 8`.
    let bright_enough = |pos: &BlockPos| -> bool {
        let sky_light = cache.get_sky_light_level_at(&pos.0);
        let block_light = cache.get_block_light_level_at(&pos.0);
        sky_light
            .saturating_sub(world.get_sky_darken() as u8)
            .max(block_light)
            > 8
    };
    let spawnable_below = |tag: &'static rocketmc_data::tag::Tag| -> bool {
        cache.get_block(&pos.down()).has_tag(tag)
    };

    // General animals (Animal#checkAnimalSpawnRules equivalent)
    if id == EntityType::CHICKEN.id
        || id == EntityType::COW.id
        || id == EntityType::DONKEY.id
        || id == EntityType::HORSE.id
        || id == EntityType::LLAMA.id
        || id == EntityType::MULE.id
        || id == EntityType::PIG.id
        || id == EntityType::SHEEP.id
        || id == EntityType::CAT.id
        || id == EntityType::PANDA.id
        || id == EntityType::TRADER_LLAMA.id
        || id == EntityType::SKELETON_HORSE.id
        || id == EntityType::BEE.id
    {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_ANIMALS_SPAWNABLE_ON)
            && bright_enough(pos);
    }

    // Animals with dedicated spawnable-on tags
    if id == EntityType::ARMADILLO.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_ARMADILLO_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::CAMEL.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_CAMELS_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::FROG.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_FROGS_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::GOAT.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_GOATS_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::MOOSHROOM.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_MOOSHROOMS_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::PARROT.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_PARROTS_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::RABBIT.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_RABBITS_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::WOLF.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_WOLVES_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::FOX.id {
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_FOXES_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::OCELOT.id {
        if random.next_bounded_i32(3) == 0 {
            return false;
        }
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_ANIMALS_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::POLAR_BEAR.id {
        let biome = cache.get_biome_for_terrain_gen(pos.0.x, pos.0.y, pos.0.z);
        if biome.has_tag(
            &rocketmc_data::tag::WorldgenBiome::MINECRAFT_POLAR_BEARS_SPAWN_ON_ALTERNATE_BLOCKS,
        ) {
            return bright_enough(pos)
                && spawnable_below(
                    &rocketmc_data::tag::Block::MINECRAFT_POLAR_BEARS_SPAWNABLE_ON_ALTERNATE,
                );
        }
        return spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_ANIMALS_SPAWNABLE_ON)
            && bright_enough(pos);
    }
    if id == EntityType::TURTLE.id {
        return pos.0.y < world.sea_level + 4
            && spawnable_below(&rocketmc_data::tag::Block::MINECRAFT_SAND)
            && bright_enough(pos);
    }

    // Fallback for any other type that still appears in a creature list.
    is_valid_spawn_floor(
        BlockAccessor::get_block_state(cache, &pos.down()),
        entity_type,
    )
}

pub fn spawn_mobs_for_chunk_generation(
    world: &Arc<World>,
    cache: &mut dyn GenerationCache,
    biome: &'static Biome,
    chunk_x: i32,
    chunk_z: i32,
) {
    let mob_settings = &biome.spawners;
    let creatures = &mob_settings.creature;
    let probability = biome.creature_spawn_probability;

    if creatures.is_empty() || !probability.is_finite() || !(0.0..1.0).contains(&probability) {
        return;
    }

    let xo = chunk_x.wrapping_mul(16);
    let zo = chunk_z.wrapping_mul(16);
    let world_generator = world.level.world_gen.load();
    let legacy_random_source = match &**world_generator {
        rocketmc_world::generation::generator::WorldGenerator::Noise(generator) => {
            generator.settings.legacy_random_source
        }
        rocketmc_world::generation::generator::WorldGenerator::Flat(_)
        | rocketmc_world::generation::generator::WorldGenerator::Custom(_) => false,
    };
    let (population_seed, mut random) =
        chunk_generation_spawn_rng(world.level.seed.0, chunk_x, chunk_z, legacy_random_source);
    let mut spawned_entity_index = 0u64;

    // Chunk-generation selection, placement, and spawn-rule checks use only
    // this chunk-derived RNG. Type-specific `finalize_spawn` implementations
    // still own separate runtime randomness and remain a parity gap. The biome
    // probability is decoded from the 26.3 environment attribute.
    while random.next_f32() < probability {
        let Some(spawner_data) = choose_weighted_with_random(creatures, &mut random) else {
            break;
        };

        let count = random.next_inbetween_i32(
            spawner_data.min_count,
            spawner_data.max_count.max(spawner_data.min_count),
        );
        let name = spawner_data
            .r#type
            .strip_prefix("minecraft:")
            .unwrap_or(spawner_data.r#type);
        let Some(entity_type) = EntityType::from_name(name) else {
            // Skip unknown types instead of aborting the whole spawn cycle.
            continue;
        };

        let mut x = xo + random.next_bounded_i32(16);
        let mut z = zo + random.next_bounded_i32(16);
        let start_x = x;
        let start_z = z;

        let mut group_data = None;
        for _ in 0..count {
            let mut success = false;

            for _ in 0..4 {
                if success {
                    break;
                }

                let pos = get_top_non_colliding_pos(world, cache, entity_type, x, z);

                if entity_type.summonable && is_spawn_position_ok_cache(cache, &pos, entity_type) {
                    let width = f64::from(entity_type.dimension[0]);
                    let fx =
                        (f64::from(x)).clamp(f64::from(xo) + width, f64::from(xo) + 16.0 - width);
                    let fz =
                        (f64::from(z)).clamp(f64::from(zo) + width, f64::from(zo) + 16.0 - width);
                    let spawn_pos_f64 = Vector3::new(fx, f64::from(pos.0.y), fz);
                    let check_pos = BlockPos::new(fx.floor() as i32, pos.0.y, fz.floor() as i32);

                    if world.is_space_empty(entity_type.get_spawn_bounding_box(
                        fx,
                        f64::from(pos.0.y),
                        fz,
                    )) && check_worldgen_spawn_rules(
                        world,
                        cache,
                        entity_type,
                        &check_pos,
                        &mut random,
                    ) {
                        let entity_uuid = chunk_generation_spawn_uuid(
                            population_seed,
                            world.dimension.minecraft_name,
                            spawned_entity_index,
                        );
                        spawned_entity_index = spawned_entity_index.wrapping_add(1);
                        let entity = from_type(entity_type, spawn_pos_f64, world, entity_uuid);
                        entity
                            .get_entity()
                            .set_rotation(random.next_f32() * 360.0, 0.0);
                        group_data = finalize_spawn(
                            &entity,
                            world,
                            crate::entity::mob::spawn::EntitySpawnReason::ChunkGeneration,
                            group_data,
                        );
                        world.spawn_entity_non_save(entity);
                        success = true;
                    }
                }

                x += random.next_bounded_i32(5) - random.next_bounded_i32(5);
                z += random.next_bounded_i32(5) - random.next_bounded_i32(5);
                while x < xo || x >= xo + 16 || z < zo || z >= zo + 16 {
                    x = start_x + random.next_bounded_i32(5) - random.next_bounded_i32(5);
                    z = start_z + random.next_bounded_i32(5) - random.next_bounded_i32(5);
                }
            }
        }
    }
}

/// Returns the deterministic population seed and RNG for chunk-generation
/// creature spawning. The active noise settings select the legacy or modern
/// worldgen source, and coordinates use the chunk's minimum block position.
fn chunk_generation_spawn_rng(
    world_seed: u64,
    chunk_x: i32,
    chunk_z: i32,
    legacy_random_source: bool,
) -> (u64, RandomGenerator) {
    let block_x = chunk_x.wrapping_mul(16);
    let block_z = chunk_z.wrapping_mul(16);
    if legacy_random_source {
        let population_seed = LegacyRand::get_population_seed(world_seed, block_x, block_z);
        (
            population_seed,
            RandomGenerator::Legacy(LegacyRand::from_seed(population_seed)),
        )
    } else {
        let population_seed = WorldgenRandom::get_population_seed(world_seed, block_x, block_z);
        (
            population_seed,
            RandomGenerator::Worldgen(WorldgenRandom::from_seed(population_seed)),
        )
    }
}

/// Produces a stable UUID for a mob created during chunk generation. UUID
/// derivation is deliberately isolated from the spawn RNG so assigning an ID
/// cannot change subsequent vanilla spawn choices or positions.
fn chunk_generation_spawn_uuid(
    population_seed: u64,
    dimension_name: &str,
    entity_index: u64,
) -> Uuid {
    let stage_salt = java_string_hash("rocketmc:chunk_generation_spawn_uuid") as u32 as u64;
    let dimension_salt = java_string_hash(dimension_name) as u32 as u64;
    let uuid_seed = population_seed ^ stage_salt ^ dimension_salt ^ entity_index;
    let mut random = LegacyRand::from_seed(uuid_seed);
    let mut bytes = [0u8; 16];
    bytes[..8].copy_from_slice(&random.next_i64().to_be_bytes());
    bytes[8..].copy_from_slice(&random.next_i64().to_be_bytes());
    // Keep UUIDs in the conventional RFC 4122 variant/version-4 shape while
    // sourcing every bit from the deterministic per-chunk generator above.
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

pub fn get_top_non_colliding_pos(
    world: &World,
    cache: &dyn GenerationCache,
    entity_type: &'static EntityType,
    x: i32,
    z: i32,
) -> BlockPos {
    let mut y = cache.get_top_y(&entity_type.spawn_restriction.heightmap, x, z);
    let mut pos_vec = Vector3::new(x, y, z);
    let min_y = world.min_y;

    if world.dimension.has_ceiling {
        loop {
            y -= 1;
            pos_vec.y = y;
            if GenerationCache::get_block_state(cache, &pos_vec)
                .to_state()
                .is_air()
                || y <= min_y
            {
                break;
            }
        }

        loop {
            y -= 1;
            pos_vec.y = y;
            if !GenerationCache::get_block_state(cache, &pos_vec)
                .to_state()
                .is_air()
                || y <= min_y
            {
                break;
            }
        }
    }

    let pos = BlockPos::new(x, y, z);

    adjust_spawn_position_cache(world, cache, pos, entity_type)
}

pub fn adjust_spawn_position_cache(
    world: &World,
    cache: &dyn GenerationCache,
    pos: BlockPos,
    entity_type: &'static EntityType,
) -> BlockPos {
    if matches!(
        entity_type.spawn_restriction.location,
        SpawnLocation::OnGround
    ) {
        let below = pos.down();
        let state = GenerationCache::get_block_state(cache, &below.0).to_state();
        let block = Block::from_state_id(state.id);

        // Vanilla `NaturalSpawner.getSpawnPos` uses the same pathfindable
        // check as the live-world variant (`isPathfindable(LAND)`), not a
        // full-cube-and-liquid approximation.
        if world
            .block_registry
            .is_pathfindable(block, state, PathComputationType::Land)
        {
            return below;
        }
    }
    pos
}

pub fn adjust_spawn_position(
    world: &World,
    pos: BlockPos,
    entity_type: &'static EntityType,
) -> BlockPos {
    if matches!(
        entity_type.spawn_restriction.location,
        SpawnLocation::OnGround
    ) {
        let below = pos.down();
        let (block, state) = world.get_block_and_state(&below);
        if world
            .block_registry
            .is_pathfindable(block, state, PathComputationType::Land)
        {
            return below;
        }
    }
    pos
}

#[allow(clippy::too_many_lines)]
pub fn spawn_category_for_position(
    category: &'static MobCategory,
    world: &Arc<World>,
    pos: BlockPos,
    chunk_pos: &Vector2<i32>,
    spawn_state: &SpawnState,
    is_thundering: bool,
) -> Vec<Arc<dyn EntityBase>> {
    let mut batch_buffer = Vec::new();
    let y_start = pos.0.y;
    let state = world.get_block_state(&pos);
    // Vanilla `spawnCategoryForPosition`: only redstone-conducting blocks
    // abort the pack spawn here. Water and glass-like blocks continue into
    // the per-mob checks, where the placement-type rules sort them out.
    if state.is_solid_block() {
        return batch_buffer;
    }

    let mut cluster_size = 0;

    for _ in 0..3 {
        let mut x = pos.0.x;
        let mut z = pos.0.z;
        let mut current_spawner: Option<SpawnListEntry> = None;
        let mut max = (rng().random::<f32>() * 4.0).ceil() as i32;
        let mut group_size = 0;
        let mut group_data = None;
        let mut ll = 0;

        while ll < max {
            x += rng().random_range(0..6) - rng().random_range(0..6);
            z += rng().random_range(0..6) - rng().random_range(0..6);
            let check_pos = BlockPos::new(x, y_start, z);
            let xx = f64::from(x) + 0.5;
            let zz = f64::from(z) + 0.5;

            let nearest_player_distance_sq = spawn_state
                .local_mob_cap_calculator
                .nearest_player_distance_sq(world, xx, f64::from(y_start), zz);

            if let Some(player_distance_sq) = nearest_player_distance_sq
                && is_right_distance_to_player_and_spawn_point(
                    world,
                    &check_pos,
                    chunk_pos,
                    player_distance_sq,
                )
            {
                if current_spawner.is_none() {
                    let Some(spawner) = get_random_spawn_mob_at(world, category, &check_pos) else {
                        break;
                    };
                    current_spawner = Some(spawner);
                    max = spawner.min_count
                        + rng().random_range(0..=(spawner.max_count - spawner.min_count).max(0));
                }
                let Some(spawner) = current_spawner else {
                    break;
                };
                let name = spawner
                    .r#type
                    .strip_prefix("minecraft:")
                    .unwrap_or(spawner.r#type);
                let Some(entity_type) = EntityType::from_name(name) else {
                    break;
                };

                if is_valid_spawn_position_for_type(
                    world,
                    &check_pos,
                    category,
                    entity_type,
                    spawner.r#type,
                    player_distance_sq,
                    is_thundering,
                ) && spawn_state.can_spawn(entity_type, &check_pos, world)
                {
                    let spawn_pos_f64 = Vector3::new(xx, f64::from(y_start), zz);
                    let entity = from_type(entity_type, spawn_pos_f64, world, Uuid::new_v4());
                    entity
                        .get_entity()
                        .set_rotation(rng().random::<f32>() * 360.0, 0.0);

                    let is_valid_for_mob = entity.get_mob().is_none_or(|mob| {
                        let despawn_dist = f64::from(entity_type.category.despawn_distance);
                        !(player_distance_sq > despawn_dist * despawn_dist
                            && mob.remove_when_far_away(player_distance_sq))
                    });

                    if is_valid_for_mob {
                        group_data = finalize_spawn(
                            &entity,
                            world,
                            crate::entity::mob::spawn::EntitySpawnReason::Natural,
                            group_data,
                        );
                        cluster_size += 1;
                        group_size += 1;
                        let max_group_size_reached = entity
                            .get_mob()
                            .is_some_and(|mob| mob.is_max_group_size_reached(group_size));
                        batch_buffer.push(entity.clone());
                        spawn_state.after_spawn(world, &entity, &check_pos);
                        if cluster_size >= entity_type.limit_per_chunk {
                            return batch_buffer;
                        }

                        if max_group_size_reached {
                            break;
                        }
                    }
                }
            }

            ll += 1;
        }
    }
    batch_buffer
}

#[must_use]
pub fn get_nearest_player(pos: &Vector3<f64>, player_positions: &[Vector3<f64>]) -> f64 {
    let mut min_dst_sq = f64::MAX;

    for player_pos in player_positions {
        let cur_dst_sq = player_pos.squared_distance_to_vec(pos);
        if cur_dst_sq < min_dst_sq {
            min_dst_sq = cur_dst_sq;
        }
    }
    min_dst_sq
}

#[must_use]
pub fn is_right_distance_to_player_and_spawn_point(
    world: &World,
    pos: &BlockPos,
    chunk_pos: &Vector2<i32>,
    nearest_player_distance_sq: f64,
) -> bool {
    if nearest_player_distance_sq <= 576.0 {
        return false;
    }

    if world.dimension == Dimension::OVERWORLD {
        let level_info = world.level_info.load();
        let dx = f64::from(level_info.spawn_x - pos.0.x);
        let dy = (f64::from(level_info.spawn_y) + 0.5) - f64::from(pos.0.y);
        let dz = f64::from(level_info.spawn_z - pos.0.z);
        if dx * dx + dy * dy + dz * dz < 576.0 {
            return false;
        }
    }

    let chunk_x = get_section_cord(pos.0.x);
    let chunk_z = get_section_cord(pos.0.z);
    let target_chunk = Vector2::new(chunk_x, chunk_z);
    target_chunk == *chunk_pos
        || (world
            .active_chunks
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(&target_chunk)
            && world
                .worldborder
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains_block(pos.0.x, pos.0.z))
}

/// The data-file name of a [`MobCategory`], matching the `category` keys of
/// structure spawn overrides.
const fn mob_category_name(category: &MobCategory) -> &'static str {
    match category.id {
        id if id == MobCategory::MONSTER.id => "monster",
        id if id == MobCategory::CREATURE.id => "creature",
        id if id == MobCategory::AMBIENT.id => "ambient",
        id if id == MobCategory::AXOLOTLS.id => "axolotls",
        id if id == MobCategory::UNDERGROUND_WATER_CREATURE.id => "underground_water_creature",
        id if id == MobCategory::WATER_CREATURE.id => "water_creature",
        id if id == MobCategory::WATER_AMBIENT.id => "water_ambient",
        _ => "misc",
    }
}

/// The biome's spawn list of `category` (vanilla `MobSpawnSettings.getSpawner`).
const fn biome_spawners_for(biome: &'static Biome, category: &MobCategory) -> &'static [Spawner] {
    match category.id {
        id if id == MobCategory::MONSTER.id => biome.spawners.monster,
        id if id == MobCategory::CREATURE.id => biome.spawners.creature,
        id if id == MobCategory::AMBIENT.id => biome.spawners.ambient,
        id if id == MobCategory::AXOLOTLS.id => biome.spawners.axolotls,
        id if id == MobCategory::UNDERGROUND_WATER_CREATURE.id => {
            biome.spawners.underground_water_creature
        }
        id if id == MobCategory::WATER_CREATURE.id => biome.spawners.water_creature,
        id if id == MobCategory::WATER_AMBIENT.id => biome.spawners.water_ambient,
        _ => biome.spawners.misc,
    }
}

/// One entry of whichever spawn list applies at a position: a biome spawner
/// (`Spawner`) or a structure spawn override (`SpawnEntry`).
#[derive(Clone, Copy, Debug)]
pub struct SpawnListEntry {
    pub r#type: &'static str,
    pub weight: i32,
    pub min_count: i32,
    pub max_count: i32,
}

impl SpawnListEntry {
    const fn from_biome(spawner: &Spawner) -> Self {
        Self {
            r#type: spawner.r#type,
            weight: spawner.weight,
            min_count: spawner.min_count,
            max_count: spawner.max_count,
        }
    }

    const fn from_structure(entry: &SpawnEntry) -> Self {
        Self {
            r#type: entry.entity_type,
            weight: entry.weight as i32,
            min_count: entry.min_count as i32,
            max_count: entry.max_count as i32,
        }
    }
}

/// The spawn weight of a spawn-list entry, shared by biome spawners and
/// structure spawn overrides.
trait SpawnListWeight {
    fn spawn_weight(&self) -> i64;
}

impl SpawnListWeight for Spawner {
    fn spawn_weight(&self) -> i64 {
        i64::from(self.weight)
    }
}

impl SpawnListWeight for SpawnEntry {
    fn spawn_weight(&self) -> i64 {
        i64::from(self.weight)
    }
}

/// Picks a generation spawn entry using the supplied deterministic RNG.
/// Invalid/overflowing lists are skipped instead of falling back to global RNG.
fn choose_weighted_with_random<'a, T: SpawnListWeight>(
    entries: &'a [T],
    random: &mut impl RandomImpl,
) -> Option<&'a T> {
    let total = entries
        .iter()
        .filter_map(|entry| {
            let weight = entry.spawn_weight();
            (weight > 0).then_some(weight)
        })
        .try_fold(0i64, i64::checked_add)?;
    let total = i32::try_from(total).ok()?;
    if total <= 0 {
        return None;
    }

    let mut pick = i64::from(random.next_bounded_i32(total));
    for entry in entries {
        let weight = entry.spawn_weight();
        if weight <= 0 {
            continue;
        }
        pick -= weight;
        if pick < 0 {
            return Some(entry);
        }
    }
    None
}

/// Picks a spawn-list entry, weighted by each entry's weight (vanilla
/// `WeightedRandom` semantics). Falls back to a uniform choice when the total
/// weight is not positive.
fn choose_weighted<T: SpawnListWeight>(entries: &[T]) -> Option<&T> {
    let total: i64 = entries.iter().map(|e| e.spawn_weight().max(1)).sum();
    if total <= 0 {
        return entries.choose(&mut rng());
    }
    let mut pick = rng().random_range(0..total);
    entries
        .iter()
        .find(|entry| {
            pick -= entry.spawn_weight().max(1);
            pick < 0
        })
        .or_else(|| entries.choose(&mut rng()))
}

/// Vanilla `NaturalSpawner.mobsAt`: whether `spawner_type` is in the spawn
/// list that applies to `category` at `pos`. Structure spawn overrides take
/// priority over the biome's list, so a witch may only spawn in a swamp hut's
/// monster list, only guardians spawn as monsters inside an ocean monument,
/// and the empty overrides of e.g. an ancient city block the category.
#[must_use]
pub fn can_spawn_mob_at(
    world: &World,
    category: &'static MobCategory,
    spawner_type: &'static str,
    pos: &BlockPos,
) -> bool {
    let target = spawner_type
        .strip_prefix("minecraft:")
        .unwrap_or(spawner_type);
    let generator = world.level.world_gen.load_full();
    if let Some(overrides) = structure_spawn_list_at(*pos, mob_category_name(category), &generator)
    {
        return overrides.iter().any(|entry| {
            let name = entry
                .entity_type
                .strip_prefix("minecraft:")
                .unwrap_or(entry.entity_type);
            name == target
        });
    }
    let biome = world.level.get_rough_biome(pos);
    biome_spawners_for(biome, category).iter().any(|s| {
        let name = s.r#type.strip_prefix("minecraft:").unwrap_or(s.r#type);
        name == target
    })
}

/// Vanilla `NaturalSpawner.getRandomSpawnMobAt`: picks the mob type for a
/// spawn attempt from the list that applies at `block_pos` — structure spawn
/// overrides first, otherwise the biome's list.
#[must_use]
pub fn get_random_spawn_mob_at(
    world: &Arc<World>,
    category: &'static MobCategory,
    block_pos: &BlockPos,
) -> Option<SpawnListEntry> {
    let biome = world.level.get_rough_biome(block_pos);
    if category == &MobCategory::WATER_AMBIENT
        && biome.has_tag(&MINECRAFT_REDUCE_WATER_AMBIENT_SPAWNS)
        && rng().random::<f32>() < 0.98f32
    {
        return None;
    }

    let generator = world.level.world_gen.load_full();
    if let Some(overrides) =
        structure_spawn_list_at(*block_pos, mob_category_name(category), &generator)
    {
        return choose_weighted(overrides).map(SpawnListEntry::from_structure);
    }

    let spawners = biome_spawners_for(biome, category);
    choose_weighted(spawners).map(SpawnListEntry::from_biome)
}

#[must_use]
pub fn is_valid_spawn_position_for_type(
    world: &Arc<World>,
    block_pos: &BlockPos,
    category: &'static MobCategory,
    entity_type: &'static EntityType,
    spawner_type: &'static str,
    distance: f64,
    is_thundering: bool,
) -> bool {
    if category == &MobCategory::MISC || entity_type.category == &MobCategory::MISC {
        return false;
    }
    if !entity_type.can_spawn_far_from_player
        && distance
            > f64::from(entity_type.category.despawn_distance)
                * f64::from(entity_type.category.despawn_distance)
    {
        return false;
    }
    if !entity_type.summonable || !can_spawn_mob_at(world, category, spawner_type, block_pos) {
        return false;
    }
    if !is_spawn_position_ok(world, block_pos, entity_type) {
        return false;
    }
    if !check_spawn_rules(
        entity_type,
        world,
        block_pos,
        is_thundering,
        crate::entity::mob::spawn::EntitySpawnReason::Natural,
    ) {
        return false;
    }
    if !world.is_space_empty(entity_type.get_spawn_bounding_box(
        f64::from(block_pos.0.x) + 0.5,
        f64::from(block_pos.0.y),
        f64::from(block_pos.0.z) + 0.5,
    )) {
        return false;
    }
    true
}

#[must_use]
pub fn is_spawn_position_ok(
    world: &Arc<World>,
    block_pos: &BlockPos,
    entity_type: &'static EntityType,
) -> bool {
    let within_bounds = world
        .worldborder
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains_block(block_pos.0.x, block_pos.0.z);

    match entity_type.spawn_restriction.location {
        SpawnLocation::InLava => {
            within_bounds && world.get_fluid(block_pos).has_tag(&MINECRAFT_LAVA)
        }
        SpawnLocation::InWater => {
            if !within_bounds {
                return false;
            }
            // Vanilla `SpawnLocationTypes.IN_WATER`: water fluid at the
            // position (a source, flowing water, a waterlogged block or a
            // bubble column all count), and the block above must not be a
            // redstone conductor. The "water below the position" part of the
            // fish/squid/drowned rules lives in their own per-mob checks —
            // axolotls spawn on clay, where the block below never holds
            // fluid.
            world.get_fluid(block_pos).has_tag(&MINECRAFT_WATER)
                && !world.get_block_state(&block_pos.up()).is_solid_block()
        }
        SpawnLocation::OnGround => {
            if !within_bounds {
                return false;
            }
            let down = world.get_block_state(&block_pos.down());
            let up = world.get_block_state(&block_pos.up());
            let cur = world.get_block_state(block_pos);
            let is_valid_spawn_below = is_valid_spawn_floor(down, entity_type);

            if is_valid_spawn_below {
                is_valid_empty_spawn_block(cur, entity_type)
                    && is_valid_empty_spawn_block(up, entity_type)
            } else {
                false
            }
        }
        SpawnLocation::Unrestricted => true,
    }
}

#[must_use]
pub fn is_spawn_position_ok_cache(
    cache: &dyn GenerationCache,
    block_pos: &BlockPos,
    entity_type: &'static EntityType,
) -> bool {
    let pos_vec = block_pos.0;
    let state = GenerationCache::get_block_state(cache, &pos_vec).to_state();

    match entity_type.spawn_restriction.location {
        SpawnLocation::InLava => {
            state.is_liquid() && Block::from_state_id(state.id).has_tag(&MINECRAFT_LAVA)
        }
        SpawnLocation::InWater => {
            // Same rule as [`is_spawn_position_ok`]'s live-world branch: water
            // fluid at the position, non-conducting block above.
            let (fluid, _) = cache.get_fluid_and_fluid_state(&pos_vec);
            let above_not_conducting = !GenerationCache::get_block_state(cache, &block_pos.up().0)
                .to_state()
                .is_solid_block();

            fluid.has_tag(&MINECRAFT_WATER) && above_not_conducting
        }
        SpawnLocation::OnGround => {
            let down_pos = block_pos.down().0;
            let up_pos = block_pos.up().0;

            let down = GenerationCache::get_block_state(cache, &down_pos).to_state();
            let up = GenerationCache::get_block_state(cache, &up_pos).to_state();

            let is_valid_spawn_below = is_valid_spawn_floor(down, entity_type);

            if is_valid_spawn_below {
                is_valid_empty_spawn_block(state, entity_type)
                    && is_valid_empty_spawn_block(up, entity_type)
            } else {
                false
            }
        }
        SpawnLocation::Unrestricted => true,
    }
}

#[must_use]
pub fn is_valid_empty_spawn_block(
    state: &'static BlockState,
    entity_type: &'static EntityType,
) -> bool {
    if state.is_full_cube() {
        return false;
    }
    // Vanilla `BlockState.isSignalSource`: redstone power and transmission
    // components (pressure plates, buttons, levers, wire, repeaters, …)
    // never host a spawn — the check mob-proofing builds rely on.
    if is_signal_source(Block::from_state_id(state.id)) {
        return false;
    }
    // Vanilla reads the position's *fluid state*: a waterlogged block counts
    // as a fluid even though the block itself is not a liquid.
    if World::get_fluid_from_state_id(state.id) != &Fluid::EMPTY {
        return false;
    }
    if Block::from_state_id(state.id).has_tag(&MINECRAFT_PREVENT_MOB_SPAWNING_INSIDE) {
        return false;
    }
    !is_block_dangerous(entity_type, state)
}

/// Vanilla `BlockState.isSignalSource()`: the blocks that emit — or, for
/// redstone dust, transmit — a redstone signal and therefore prevent mobs
/// from spawning in them.
#[must_use]
fn is_signal_source(block: &Block) -> bool {
    block.has_tag(&MINECRAFT_BUTTONS)
        || block.has_tag(&MINECRAFT_PRESSURE_PLATES)
        || block.id == Block::REDSTONE_WIRE.id
        || block.id == Block::REDSTONE_TORCH.id
        || block.id == Block::REDSTONE_WALL_TORCH.id
        || block.id == Block::REDSTONE_BLOCK.id
        || block.id == Block::LEVER.id
        || block.id == Block::TRIPWIRE_HOOK.id
        || block.id == Block::DETECTOR_RAIL.id
        || block.id == Block::DAYLIGHT_DETECTOR.id
        || block.id == Block::OBSERVER.id
        || block.id == Block::TARGET.id
        || block.id == Block::LIGHTNING_ROD.id
        || block.id == Block::SCULK_SENSOR.id
        || block.id == Block::CALIBRATED_SCULK_SENSOR.id
        || block.id == Block::COMPARATOR.id
        || block.id == Block::REPEATER.id
        || block.id == Block::CRAFTER.id
        // Copper bulbs come in waxed and weathered variants, so match by name.
        || block.name.ends_with("copper_bulb")
}

#[must_use]
pub(crate) fn is_valid_spawn_floor(
    state: &'static BlockState,
    entity_type: &'static EntityType,
) -> bool {
    match Block::from_state_id(state.id).spawn_floor_predicate() {
        SpawnFloorPredicate::Default => {
            state.is_side_solid(BlockDirection::Up) && state.luminance < 14
        }
        SpawnFloorPredicate::Never => false,
        SpawnFloorPredicate::Always => true,
        SpawnFloorPredicate::OcelotOrParrot => {
            entity_type == &EntityType::OCELOT || entity_type == &EntityType::PARROT
        }
        SpawnFloorPredicate::PolarBear => entity_type == &EntityType::POLAR_BEAR,
        SpawnFloorPredicate::FireImmune => entity_type.fire_immune,
    }
}

fn is_block_dangerous(entity_type: &'static EntityType, state: &'static BlockState) -> bool {
    let block = Block::from_state_id(state.id);
    if !entity_type.fire_immune && is_burning_block(block, state) {
        return true;
    }
    // Foxes are unhurt by sweet berry bushes.
    if block.id == Block::SWEET_BERRY_BUSH.id {
        return entity_type != &EntityType::FOX;
    }
    // A wither rose only damages living, non-undead mobs (vanilla skips
    // undead in `WitherRoseBlock.entityInside`), so wither skeletons and
    // other undead may spawn inside one.
    if block.id == Block::WITHER_ROSE.id {
        return !entity_type.has_tag(&MINECRAFT_UNDEAD);
    }
    block.id == Block::CACTUS.id || block.id == Block::POWDER_SNOW.id
}

fn is_burning_block(block: &Block, state: &'static BlockState) -> bool {
    block.has_tag(&rocketmc_data::tag::Block::MINECRAFT_FIRE)
        || block.id == Block::LAVA.id
        || block.id == Block::MAGMA_BLOCK.id
        || block.id == Block::LAVA_CAULDRON.id
        // An extinguished campfire no longer burns: only lit ones are dangerous.
        || ((block.id == Block::CAMPFIRE.id || block.id == Block::SOUL_CAMPFIRE.id)
            && CampfireLikeProperties::from_state_id(state.id).lit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn chunk_generation_spawn_rng_and_uuids_are_repeatable_across_a_three_by_three_grid() {
        let collect = || {
            (-1..=1)
                .flat_map(|chunk_x| (-1..=1).map(move |chunk_z| (chunk_x, chunk_z)))
                .map(|(chunk_x, chunk_z)| {
                    let (population_seed, mut random) =
                        chunk_generation_spawn_rng(42, chunk_x, chunk_z, false);
                    let draws: [i64; 4] = std::array::from_fn(|_| random.next_i64());
                    let uuids = (0..3)
                        .map(|entity_index| {
                            chunk_generation_spawn_uuid(
                                population_seed,
                                "minecraft:overworld",
                                entity_index,
                            )
                        })
                        .collect::<Vec<_>>();
                    ((chunk_x, chunk_z), draws, uuids)
                })
                .collect::<Vec<_>>()
        };

        let first = collect();
        let second = collect();
        assert_eq!(first, second, "same seed/chunk input must repeat exactly");

        let chunk_signatures = first
            .iter()
            .map(|(_, draws, _)| *draws)
            .collect::<HashSet<_>>();
        assert_eq!(
            chunk_signatures.len(),
            9,
            "neighboring chunks need distinct streams"
        );

        let (modern_seed, mut modern) = chunk_generation_spawn_rng(42, 0, 0, false);
        let (legacy_seed, mut legacy) = chunk_generation_spawn_rng(42, 0, 0, true);
        assert_ne!(modern_seed, legacy_seed);
        assert_ne!(modern.next_i64(), legacy.next_i64());

        let entity_uuids = first
            .iter()
            .flat_map(|(_, _, uuids)| uuids.iter().copied())
            .collect::<HashSet<_>>();
        assert_eq!(
            entity_uuids.len(),
            27,
            "spawn UUIDs must be stable and unique in the grid"
        );
    }

    #[test]
    fn chunk_generation_weighted_selection_ignores_nonpositive_weights() {
        let entries = [
            Spawner {
                r#type: "minecraft:chicken",
                weight: 0,
                min_count: 1,
                max_count: 1,
            },
            Spawner {
                r#type: "minecraft:cow",
                weight: -5,
                min_count: 1,
                max_count: 1,
            },
            Spawner {
                r#type: "minecraft:pig",
                weight: 7,
                min_count: 1,
                max_count: 1,
            },
        ];
        let mut random = RandomGenerator::Legacy(LegacyRand::from_seed(42));

        for _ in 0..32 {
            let selected = choose_weighted_with_random(&entries, &mut random);
            assert!(selected.is_some_and(|entry| std::ptr::eq(entry, &entries[2])));
        }

        let no_positive_weights = [
            Spawner {
                r#type: "minecraft:chicken",
                weight: 0,
                min_count: 1,
                max_count: 1,
            },
            Spawner {
                r#type: "minecraft:cow",
                weight: -1,
                min_count: 1,
                max_count: 1,
            },
        ];
        assert!(choose_weighted_with_random(&no_positive_weights, &mut random).is_none());
    }

    #[test]
    fn potential_change_is_finite_beyond_i32_range() {
        let origin = BlockPos::new(0, 64, 0);
        for (far, distance) in [
            (BlockPos::new(46_342, 64, 0), 46_342.0),
            (
                BlockPos::new(40_000, 64, 40_000),
                40_000f64.hypot(40_000f64),
            ),
        ] {
            let change = PointCharge(far, 1.0).get_potential_change(&origin);

            assert_eq!(change, 1.0 / distance, "wrong potential for {far:?}");
        }
    }

    #[test]
    fn vanilla_spawn_floor_predicates_are_preserved() {
        for (block, entity_type, expected) in [
            (&Block::BEDROCK, &EntityType::CREEPER, false),
            (&Block::STONE, &EntityType::CREEPER, true),
            (&Block::GLASS, &EntityType::CREEPER, false),
            (&Block::OAK_LEAVES, &EntityType::OCELOT, true),
            (&Block::OAK_LEAVES, &EntityType::CREEPER, false),
            (&Block::ICE, &EntityType::POLAR_BEAR, true),
            (&Block::ICE, &EntityType::CREEPER, false),
            (&Block::MAGMA_BLOCK, &EntityType::BLAZE, true),
            (&Block::MAGMA_BLOCK, &EntityType::CREEPER, false),
            (&Block::JACK_O_LANTERN, &EntityType::CREEPER, true),
        ] {
            assert_eq!(
                is_valid_spawn_floor(block.default_state, entity_type),
                expected,
                "{}",
                block.name
            );
        }
    }

    #[test]
    fn redstone_signal_sources_block_spawns() {
        for block in [
            &Block::REDSTONE_WIRE,
            &Block::LEVER,
            &Block::STONE_PRESSURE_PLATE,
            &Block::OAK_PRESSURE_PLATE,
            &Block::STONE_BUTTON,
            &Block::OAK_BUTTON,
            &Block::REPEATER,
            &Block::COMPARATOR,
            &Block::TRIPWIRE_HOOK,
            &Block::DETECTOR_RAIL,
            &Block::OBSERVER,
            &Block::TARGET,
        ] {
            assert!(
                !is_valid_empty_spawn_block(block.default_state, &EntityType::CREEPER),
                "{} must not host spawns",
                block.name
            );
        }
        // Ordinary non-signal blocks still can.
        assert!(is_valid_empty_spawn_block(
            Block::STONE_SLAB.default_state,
            &EntityType::CREEPER
        ));
    }

    #[test]
    fn waterlogged_blocks_read_as_fluid() {
        // Kelp contains water without being a liquid block.
        assert!(!is_valid_empty_spawn_block(
            Block::KELP.default_state,
            &EntityType::CREEPER
        ));
    }

    #[test]
    fn dangerous_blocks_respect_mob_immunities() {
        // Berry bushes only spare foxes.
        assert!(is_valid_empty_spawn_block(
            Block::SWEET_BERRY_BUSH.default_state,
            &EntityType::FOX
        ));
        assert!(!is_valid_empty_spawn_block(
            Block::SWEET_BERRY_BUSH.default_state,
            &EntityType::CREEPER
        ));
        // Wither roses only spare undead mobs (withers skeletons, zombies, …).
        assert!(is_valid_empty_spawn_block(
            Block::WITHER_ROSE.default_state,
            &EntityType::WITHER_SKELETON
        ));
        assert!(!is_valid_empty_spawn_block(
            Block::WITHER_ROSE.default_state,
            &EntityType::COW
        ));
    }

    #[test]
    fn only_lit_campfires_are_dangerous() {
        assert!(!is_valid_empty_spawn_block(
            Block::CAMPFIRE.default_state,
            &EntityType::CREEPER
        ));
        let mut props = CampfireLikeProperties::from_state_id(Block::CAMPFIRE.default_state.id);
        props.lit = false;
        let unlit = BlockState::from_id(props.to_state_id(&Block::CAMPFIRE));
        assert!(is_valid_empty_spawn_block(unlit, &EntityType::CREEPER));
    }
}
