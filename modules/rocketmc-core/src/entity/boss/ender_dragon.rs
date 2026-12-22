use rocketmc_data::damage::DamageType;
use rocketmc_data::entity::EntityType;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_data::{Block, BlockStateId};
use rocketmc_util::GameMode;
use rocketmc_util::math::boundingbox::EntityDimensions;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::{chunk::ChunkHeightmapType, world::BlockFlags};
use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use crate::entity::{
    Entity, EntityBase,
    living::LivingEntity,
    mob::{Mob, MobEntity},
    player::Player,
};

pub mod flight_history;
pub mod phase;

use flight_history::DragonFlightHistory;
use phase::{EnderDragonPhase, PhaseManager, PhaseState};

pub const NODE_COUNT: usize = 24;
pub const NODE_Y: i32 = 105;
pub const NODE_REACH_SQ: f64 = 64.0;
pub const DEATH_TIMER_MAX: i32 = 200;
const GROWL_COOLDOWN_BASE: i32 = 200;
const FLAP_SPEED: f32 = 0.2;
/// Vanilla: a beamed crystal heals the dragon 1 HP every 10 game ticks (2 HP/s).
const CRYSTAL_HEAL_INTERVAL: i32 = 10;
/// Vanilla crystal beam range: 64 blocks.
const CRYSTAL_HEAL_RANGE_SQ: f64 = 32.0 * 32.0;
/// Vanilla: destroying the crystal that is healing the dragon deals 10 damage.
const CRYSTAL_DESTRUCTION_DAMAGE: f32 = 10.0;
/// Vanilla contact damage: 10 next to the head, 5 for the body/wings/tail.
const HEAD_CONTACT_DAMAGE: f32 = 10.0;
const BODY_CONTACT_DAMAGE: f32 = 5.0;
/// Vanilla: for 10 ticks (0.5 s) after a head hit, the non-head damage
/// reduction is lifted for every source.
pub const HEAD_DAMAGE_WINDOW_TICKS: i64 = 10;

const NODE_ADJACENCY: [u32; NODE_COUNT] = [
    6146, 8197, 8202, 16404, 32808, 32848, 65696, 131392, 131712, 263424, 526848, 525313, 1581057,
    3166214, 2138120, 6373424, 4358208, 12910976, 9044480, 9706496, 15216640, 13688832, 11763712,
    8257536,
];

#[derive(Clone, Copy, Default, Debug)]
pub struct DragonNode {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl DragonNode {
    #[must_use]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    #[inline]
    #[must_use]
    pub fn dist_sq(&self, other: &Self) -> f64 {
        let (dx, dy, dz) = (self.x - other.x, self.y - other.y, self.z - other.z);
        dx * dx + dy * dy + dz * dz
    }

    #[inline]
    #[must_use]
    pub fn dist_sq_vec(&self, v: Vector3<f64>) -> f64 {
        let (dx, dy, dz) = (self.x - v.x, self.y - v.y, self.z - v.z);
        dx * dx + dy * dy + dz * dz
    }

    #[inline]
    #[must_use]
    pub const fn as_vec3(&self) -> Vector3<f64> {
        Vector3::new(self.x, self.y, self.z)
    }
}

/// A flight path over the 24 holding-pattern nodes, vanilla `Path`: an ordered
/// node list plus the index of the node currently being flown to.
#[derive(Clone, Debug)]
pub struct DragonPath {
    nodes: Vec<DragonNode>,
    index: usize,
}

impl DragonPath {
    /// Vanilla `Path.isFinished`.
    #[must_use]
    pub const fn is_finished(&self) -> bool {
        self.index >= self.nodes.len()
    }

    /// Vanilla `Path.next`: step past the current node.
    pub const fn next(&mut self) {
        self.index += 1;
    }

    /// Vanilla `Path.getCurrentNodePos`.
    #[must_use]
    pub fn current_node(&self) -> Option<DragonNode> {
        self.nodes.get(self.index).copied()
    }

    /// Skip every remaining node (vanilla: `while (!path.isFinished()) path.next()`).
    pub const fn finish(&mut self) {
        self.index = self.nodes.len();
    }
}

/// Vanilla `EnderDragon.findPath`: A* over the node graph, limited to the
/// nodes at `min_node..24` (the outer ring is skipped once every crystal is
/// gone). `final_node` is appended as the last waypoint. When `to` cannot be
/// reached the path to the node that came closest is returned, or `None` when
/// the dragon could not get anywhere.
#[must_use]
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
pub fn find_path(
    nodes: &[Option<DragonNode>; NODE_COUNT],
    from: usize,
    to: usize,
    final_node: Option<DragonNode>,
    min_node: usize,
) -> Option<DragonPath> {
    let (Some(from_node), Some(to_node)) = (
        nodes.get(from).copied().flatten(),
        nodes.get(to).copied().flatten(),
    ) else {
        return None;
    };
    let dist =
        |a: usize, b: &DragonNode| -> f64 { nodes[a].map_or(f64::MAX, |n| n.dist_sq(b).sqrt()) };

    let mut visited = [false; NODE_COUNT];
    let mut in_heap = [false; NODE_COUNT];
    let mut path_len = [0.0f64; NODE_COUNT];
    let mut weight = [0.0f64; NODE_COUNT];
    let mut previous = [usize::MAX; NODE_COUNT];

    path_len[from] = 0.0;
    weight[from] = from_node.dist_sq(&to_node).sqrt();
    in_heap[from] = true;
    let mut closest = from;

    let build = |end: usize, previous: &[usize; NODE_COUNT]| -> DragonPath {
        let mut list = Vec::new();
        let mut cur = end;
        while cur != usize::MAX {
            if let Some(n) = nodes[cur] {
                list.push(n);
            }
            cur = previous[cur];
        }
        list.reverse();
        if let Some(extra) = final_node {
            list.push(extra);
        }
        DragonPath {
            nodes: list,
            index: 0,
        }
    };

    loop {
        // Pop the open node with the lowest weight.
        let Some(cur) = (0..NODE_COUNT)
            .filter(|&i| in_heap[i])
            .min_by(|&a, &b| weight[a].total_cmp(&weight[b]))
        else {
            break;
        };
        in_heap[cur] = false;

        if cur == to {
            return Some(build(to, &previous));
        }
        if dist(cur, &to_node) < dist(closest, &to_node) {
            closest = cur;
        }
        visited[cur] = true;

        let adjacency = NODE_ADJACENCY[cur];
        for next in min_node..NODE_COUNT {
            if (adjacency >> next) & 1 == 0 || visited[next] {
                continue;
            }
            let Some(next_node) = nodes[next] else {
                continue;
            };
            let Some(cur_node) = nodes[cur] else { continue };
            let new_len = path_len[cur] + cur_node.dist_sq(&next_node).sqrt();
            if !in_heap[next] || new_len < path_len[next] {
                previous[next] = cur;
                path_len[next] = new_len;
                weight[next] = new_len + next_node.dist_sq(&to_node).sqrt();
                in_heap[next] = true;
            }
        }
    }

    if closest == from {
        None
    } else {
        Some(build(closest, &previous))
    }
}

pub struct EnderDragonPart {
    pub entity: Entity,
    pub dragon_uuid: uuid::Uuid,
    /// The head part takes full damage; every other part takes vanilla's
    /// reduced damage. `parts[0]` is the head.
    pub is_head: bool,
}

impl EnderDragonPart {
    pub const fn new(entity: Entity, dragon_uuid: uuid::Uuid, is_head: bool) -> Self {
        Self {
            entity,
            dragon_uuid,
            is_head,
        }
    }
}

/// Vanilla per-part hitbox sizes (`EnderDragon` constructor: head 1x1,
/// neck 3x3, body 5x3, tails 2x2, wings 4x2). `parts[i]` for i in 1..=8 maps
/// to these in spawn order.
const PART_DIMENSIONS: [(f32, f32); 8] = [
    (1.0, 1.0), // head
    (3.0, 3.0), // neck
    (5.0, 3.0), // body
    (2.0, 2.0), // tail 1
    (2.0, 2.0), // tail 2
    (2.0, 2.0), // tail 3
    (4.0, 2.0), // wing 1
    (4.0, 2.0), // wing 2
];

impl EntityBase for EnderDragonPart {
    fn get_entity(&self) -> &Entity {
        &self.entity
    }

    fn damage(&self, _caller: &dyn EntityBase, amount: f32, damage_type: DamageType) -> bool {
        self.damage_with_context(self, amount, damage_type, None, None, None)
    }

    /// Vanilla `EnderDragon#hurt(EnderDragonPartEntity, DamageSource, float)`:
    /// part hits route to the dragon with the raw amount. The dragon's
    /// `mob_hurt_server` resolves the part rules (head full damage, other
    /// parts vanilla's reduced damage, head-window lift) from the impact
    /// position this hit carries, so part hits and direct main-box hits share
    /// one implementation.
    fn damage_with_context(
        &self,
        _caller: &dyn EntityBase,
        amount: f32,
        damage_type: DamageType,
        position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        cause: Option<&dyn EntityBase>,
    ) -> bool {
        let world = self.entity.world.load();
        let Some(dragon_base) = world
            .entities
            .load()
            .iter()
            .find(|e| e.get_entity().entity_uuid == self.dragon_uuid)
            .cloned()
        else {
            return false;
        };
        let dragon = dragon_base.as_ref();
        dragon.damage_with_context(
            dragon,
            amount,
            damage_type,
            position.or_else(|| Some(self.entity.pos.load())),
            source,
            cause,
        )
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        None
    }
    fn can_hit(&self) -> bool {
        true
    }
}

pub struct EnderDragonEntity {
    pub mob_entity: MobEntity,
    pub parts: Vec<Arc<EnderDragonPart>>,

    pub flight_history: Mutex<DragonFlightHistory>,
    pub flap_time: Mutex<f32>,
    pub o_flap_time: Mutex<f32>,

    pub in_wall: Mutex<bool>,
    /// Vanilla `ticksSinceDeath`: counts the 200-tick death sequence up from 1
    /// once the dragon's health has reached 0.
    pub dragon_death_time: Mutex<i32>,
    /// Vanilla `damageDuringSitting`: health lost while perched or hovering.
    /// More than a quarter of max health makes the dragon take off.
    pub damage_during_sitting: Mutex<f32>,
    /// Health at the end of the previous tick, so damage from every source
    /// (melee, projectiles, explosions) is counted the same way.
    pub last_health: Mutex<f32>,

    pub nodes_initialized: Mutex<bool>,

    pub fight_origin: Mutex<BlockPos>,

    pub phase_manager: PhaseManager,
    pub phase: Mutex<EnderDragonPhase>,
    /// Per-phase working state (vanilla keeps this in the phase instances).
    pub phase_state: Mutex<PhaseState>,
    pub growl_time: Mutex<i32>,
    pub yaw_rot_accel: Mutex<f32>,

    pub nodes: Mutex<[Option<DragonNode>; NODE_COUNT]>,

    /// The end crystal currently beaming the dragon (vanilla `nearestCrystal`).
    pub healing_crystal: Mutex<Option<Arc<dyn EntityBase>>>,
    /// Counts ticks between the 1-HP healing pulses (vanilla: every 10 ticks).
    pub crystal_heal_ticks: AtomicI32,
    /// World age of the last successful head hit — for 10 ticks after it, the
    /// non-head damage reduction is lifted for every source (vanilla keeps
    /// damage reduction off while the head was recently attacked).
    pub last_head_hit_age: AtomicI64,
}

impl EnderDragonEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        entity.no_physics.store(true, Ordering::Relaxed);
        let base_id = entity.entity_id;
        let dragon_uuid = entity.entity_uuid;
        let world = entity.world.load();

        let _ = Entity::reserve_ids(8);

        let mut parts = Vec::new();
        for i in 1..=8 {
            let part_entity = Entity::from_uuid_with_id(
                base_id + i,
                uuid::Uuid::new_v4(),
                world.clone(),
                entity.pos.load(),
                &EntityType::ENDER_DRAGON,
            );
            // Vanilla sizes each part hitbox independently; the type default
            // would give every part the full 16x8 dragon box.
            let (width, height) = PART_DIMENSIONS[(i - 1) as usize];
            part_entity.set_default_dimensions(EntityDimensions::new(width, height, height / 2.0));
            let part = Arc::new(EnderDragonPart::new(part_entity, dragon_uuid, i == 1));
            // Vanilla `EnderDragon` registers the part hitboxes as live-only
            // entities; see `World::add_entity_virtual`.
            world.add_entity_virtual(part.clone());
            parts.push(part);
        }

        Arc::new(Self {
            mob_entity: MobEntity::new(entity),
            parts,
            flight_history: Mutex::new(DragonFlightHistory::default()),
            flap_time: Mutex::new(0.0),
            o_flap_time: Mutex::new(0.0),
            in_wall: Mutex::new(false),
            dragon_death_time: Mutex::new(0),
            damage_during_sitting: Mutex::new(0.0),
            last_health: Mutex::new(-1.0),
            nodes_initialized: Mutex::new(false),
            fight_origin: Mutex::new(BlockPos::new(0, 128, 0)),
            phase_manager: PhaseManager::new(),
            phase: Mutex::new(EnderDragonPhase::HoldingPattern),
            phase_state: Mutex::new(PhaseState::default()),
            growl_time: Mutex::new(GROWL_COOLDOWN_BASE),
            yaw_rot_accel: Mutex::new(0.0),
            nodes: Mutex::new([None; NODE_COUNT]),
            healing_crystal: Mutex::new(None),
            crystal_heal_ticks: AtomicI32::new(0),
            last_head_hit_age: AtomicI64::new(0),
        })
    }

    pub fn set_fight_origin(&self, pos: BlockPos) {
        if let (Ok(mut initialized), Ok(mut origin)) = (
            self.nodes_initialized.try_lock(),
            self.fight_origin.try_lock(),
        ) && *origin != pos
        {
            *origin = pos;
            *initialized = false;
        }
    }

    pub fn set_phase(&self, phase_type: EnderDragonPhase) {
        let mut phase_type = phase_type;
        let current_phase = self.current_phase();
        if current_phase == phase_type {
            return;
        }

        // Bukkit fires this after the same-phase check; handlers may pick another phase.
        // The phase lock is not held, so a handler can read the dragon's phase.
        if let Some(server) = self.mob_entity.living_entity.entity.get_server() {
            let mut event =
                crate::plugin::api::events::entity::ender_dragon_change_phase::EnderDragonChangePhaseEvent::new(
                    self.mob_entity.living_entity.entity.entity_id,
                    current_phase.event_name().to_string(),
                    phase_type.event_name().to_string(),
                );
            server.plugin_manager.fire_blocking(&server, &mut event);
            if event.cancelled {
                return;
            }
            if let Some(changed) = EnderDragonPhase::from_event_name(&event.new_phase) {
                phase_type = changed;
            }
        }

        let mut phase_lock = self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *phase_lock == phase_type {
            return;
        }

        let old_phase = self.phase_manager.get_phase(*phase_lock);
        old_phase.end(self);

        *phase_lock = phase_type;

        // Vanilla syncs the phase through the `DATA_PHASE` entity property
        // (network id 16) so the client animates landing, perching and
        // hovering; without it the remote dragon freezes in the circling
        // pose no matter what the AI does.
        self.mob_entity.living_entity.entity.set_synced_data(
            rocketmc_data::tracked_data::ender_dragon::DATA_PHASE,
            phase_type.vanilla_network_id(),
        );

        let new_phase = self.phase_manager.get_phase(phase_type);
        new_phase.begin(self);
    }

    fn ensure_nodes_initialized(&self) {
        let mut initialized = self
            .nodes_initialized
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *initialized {
            return;
        }

        let world = self.mob_entity.living_entity.entity.world.load();
        let fight_origin = self
            .fight_origin
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        let mut nodes = self
            .nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for i in 0..NODE_COUNT {
            let mut y_adjustment = 5;
            let node_x;
            let node_z;

            if i < 12 {
                node_x = fight_origin.0.x
                    + (60.0 * ((i as f32) * std::f32::consts::TAU / 12.0).cos()) as i32;
                node_z = fight_origin.0.z
                    + (60.0 * ((i as f32) * std::f32::consts::TAU / 12.0).sin()) as i32;
            } else if i < 20 {
                let multiplier = i - 12;
                node_x = fight_origin.0.x
                    + (40.0 * ((multiplier as f32) * std::f32::consts::TAU / 8.0).cos()) as i32;
                node_z = fight_origin.0.z
                    + (40.0 * ((multiplier as f32) * std::f32::consts::TAU / 8.0).sin()) as i32;
                y_adjustment += 10;
            } else {
                let multiplier = i - 20;
                node_x = fight_origin.0.x
                    + (20.0 * ((multiplier as f32) * std::f32::consts::TAU / 4.0).cos()) as i32;
                node_z = fight_origin.0.z
                    + (20.0 * ((multiplier as f32) * std::f32::consts::TAU / 4.0).sin()) as i32;
            }

            let height =
                world.get_heightmap_height(ChunkHeightmapType::MotionBlocking, node_x, node_z);
            // Vanilla heightmap value is the first free block (highest block + 1).
            let node_y = 73.max(height + 1 + y_adjustment);
            nodes[i] = Some(DragonNode::new(node_x as f64, node_y as f64, node_z as f64));
        }

        drop(nodes);
        *initialized = true;

        // The client assumes the HOVER phase until told otherwise, so sync the
        // starting phase once.
        self.mob_entity.living_entity.entity.set_synced_data(
            rocketmc_data::tracked_data::ender_dragon::DATA_PHASE,
            self.current_phase().vanilla_network_id(),
        );
    }

    #[must_use]
    pub fn pos(&self) -> Vector3<f64> {
        self.mob_entity.living_entity.entity.pos.load()
    }

    #[must_use]
    pub fn horizontal_collision(&self) -> bool {
        self.mob_entity
            .living_entity
            .entity
            .horizontal_collision
            .load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn vertical_collision(&self) -> bool {
        self.mob_entity
            .living_entity
            .entity
            .vertical_collision
            .load(Ordering::Relaxed)
    }

    /// Locks the per-phase working state. Never hold this guard across a call
    /// to [`Self::set_phase`]: phase `begin`/`end` lock it as well.
    pub fn phase_state(&self) -> std::sync::MutexGuard<'_, PhaseState> {
        self.phase_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[must_use]
    pub fn current_phase(&self) -> EnderDragonPhase {
        *self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Vanilla `fight.getAliveEndCrystals()`, `0` when there is no fight.
    #[must_use]
    pub fn crystals_alive(&self) -> i32 {
        let world = self.mob_entity.living_entity.entity.world.load();
        world
            .dragon_fight
            .as_ref()
            .map_or(0, |fight| {
                fight
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .alive_crystals()
            })
            // The fight reports -1 until it has scanned the pillars.
            .max(0)
    }

    /// First node the dragon may use: once every crystal is gone it only flies
    /// the two inner rings (nodes 12..24), exactly like vanilla.
    fn min_node(&self) -> usize {
        if self.crystals_alive() == 0 { 12 } else { 0 }
    }

    /// Vanilla `getNearestPathNodeIndex()`.
    pub fn nearest_node_index(&self) -> usize {
        self.nearest_node_index_to(self.pos())
    }

    /// Vanilla `getNearestPathNodeIndex(x, y, z)`.
    pub fn nearest_node_index_to(&self, pos: Vector3<f64>) -> usize {
        self.ensure_nodes_initialized();
        let min = self.min_node();
        let nodes = self
            .nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Self::nearest_node_in(&nodes, pos, min)
    }

    fn nearest_node_in(
        nodes: &[Option<DragonNode>; NODE_COUNT],
        pos: Vector3<f64>,
        min_node: usize,
    ) -> usize {
        // Vanilla compares block-floored positions.
        let floored = Vector3::new(pos.x.floor(), pos.y.floor(), pos.z.floor());
        let mut best = 0;
        let mut best_dist = 10_000.0f64;
        for (i, node) in nodes.iter().enumerate().skip(min_node) {
            if let Some(node) = node {
                let d = node.dist_sq_vec(floored);
                if d < best_dist {
                    best_dist = d;
                    best = i;
                }
            }
        }
        best
    }

    /// Vanilla `findPath(from, to, finalNode)`.
    pub fn find_path(
        &self,
        from: usize,
        to: usize,
        final_node: Option<DragonNode>,
    ) -> Option<DragonPath> {
        self.ensure_nodes_initialized();
        let min = self.min_node();
        let nodes = self
            .nodes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        find_path(&nodes, from, to, final_node, min)
    }

    /// Vanilla `getTopPosition(MOTION_BLOCKING_NO_LEAVES, offsetOrigin(fightOrigin))`:
    /// the first free block above the exit podium (its centre pillar), which is
    /// where the dragon perches and where it flies to when it dies.
    #[must_use]
    pub fn podium_top(&self) -> BlockPos {
        let world = self.mob_entity.living_entity.entity.world.load();
        let origin = *self
            .fight_origin
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let x = origin.0.x;
        let z = origin.0.z;
        // `get_heightmap_height` is the highest blocking block (vanilla's
        // heightmap is that + 1) and can also be stale right after the podium
        // is placed, which left the perch ~4 blocks (the whole centre pillar)
        // too low. Walk up the pillar from the portal level instead and return
        // the first free block above it, like vanilla's heightmap position.
        let start_y = origin.0.y.max(world.min_y);
        let mut y = start_y;
        let limit = start_y + 16;
        while y < limit && world.get_block(&BlockPos::new(x, y, z)) != &Block::AIR {
            y += 1;
        }
        if y == start_y {
            // Pillar not present (unloaded / not generated): vanilla podium is
            // 4 blocks tall.
            y = start_y + 4;
        }
        BlockPos::new(x, y, z)
    }

    /// Vanilla `getClosestPlayer(createAttackable().ignoreVisibility(), dragon, x, y, z)`:
    /// the nearest survival/adventure player, optionally within `max_distance`
    /// and passing `extra`.
    pub fn closest_attackable_player(
        &self,
        from: Vector3<f64>,
        max_distance: Option<f64>,
        extra: impl Fn(&Player) -> bool,
    ) -> Option<Arc<Player>> {
        let world = self.mob_entity.living_entity.entity.world.load();
        world.get_nearest_player(from, max_distance.unwrap_or(1024.0), |p| {
            !matches!(p.gamemode.load(), GameMode::Creative | GameMode::Spectator)
                && p.living_entity.health.load() > 0.0
                && extra(p)
        })
    }

    /// World position of the head part's feet.
    #[must_use]
    pub fn head_pos(&self) -> Vector3<f64> {
        self.parts[0].entity.pos.load()
    }

    /// Vanilla `head.getBodyY(0.5)`.
    #[must_use]
    pub fn head_body_y(&self) -> f64 {
        let head = &self.parts[0].entity;
        head.pos.load().y + f64::from(head.height()) * 0.5
    }

    /// Horizontal speed of the dragon.
    fn horizontal_speed(&self) -> f32 {
        let v = self.mob_entity.living_entity.entity.velocity.load();
        v.x.hypot(v.z) as f32
    }

    /// Vanilla `AbstractPhase.getYawAcceleration`: the turn rate shrinks the
    /// faster the dragon flies, so it can bank tightly at low speed.
    #[must_use]
    pub fn default_yaw_acceleration(&self) -> f32 {
        let f = self.horizontal_speed() + 1.0;
        let g = f.min(40.0);
        0.7 / g / f
    }

    /// Vanilla `getYawAcceleration` for `LandingPhase`.
    #[must_use]
    pub fn landing_yaw_acceleration(&self) -> f32 {
        let f = self.horizontal_speed() + 1.0;
        let g = f.min(40.0);
        g / f
    }

    pub fn move_relative(&self, speed: f32, relative_movement: Vector3<f64>) {
        let yaw = self.mob_entity.living_entity.entity.yaw.load();
        let movement = Self::get_relative_movement(relative_movement, speed, yaw);
        let entity = &self.mob_entity.living_entity.entity;
        let vel = entity.velocity.load();
        entity.velocity.store(vel + movement);
    }

    fn get_relative_movement(
        relative_movement: Vector3<f64>,
        speed: f32,
        yaw: f32,
    ) -> Vector3<f64> {
        let dist = relative_movement.length_squared();
        if dist < 1.0E-7 {
            return Vector3::new(0.0, 0.0, 0.0);
        }
        let vec = if dist > 1.0 {
            relative_movement.normalize()
        } else {
            relative_movement
        } * (speed as f64);
        let sin = (yaw * (std::f32::consts::PI / 180.0)).sin() as f64;
        let cos = (yaw * (std::f32::consts::PI / 180.0)).cos() as f64;
        Vector3::new(vec.x * cos - vec.z * sin, vec.y, vec.z * cos + vec.x * sin)
    }

    /// The flight code of vanilla `EnderDragon.aiStep`: accelerate towards the
    /// phase's path target, turn, **move**, then apply drag. The dragon moves
    /// itself (generic travel is disabled, see [`Mob::travel`]) because vanilla
    /// moves it with the velocity from *before* the drag step.
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    fn fly_toward_target(&self, target: Vector3<f64>, phase: &dyn phase::Phase) {
        let entity = &self.mob_entity.living_entity.entity;
        let pos = entity.pos.load();
        let xdd = target.x - pos.x;
        let mut ydd = target.y - pos.y;
        let zdd = target.z - pos.z;
        let dist_sq = xdd * xdd + ydd * ydd + zdd * zdd;

        let max_y = f64::from(phase.max_y_acceleration());
        let horizontal_dist = xdd.hypot(zdd);
        if horizontal_dist > 0.0 {
            ydd = (ydd / horizontal_dist).clamp(-max_y, max_y);
        }

        let mut vel = entity.velocity.load();
        vel.y += ydd * 0.01;
        entity.velocity.store(vel);

        let mut yaw = entity.yaw.load();
        yaw = wrap_degrees(yaw);
        entity.yaw.store(yaw);

        let aim_diff = target - pos;
        let aim = if aim_diff.length_squared() > 1e-12 {
            aim_diff.normalize()
        } else {
            Vector3::new(0.0, 0.0, 0.0)
        };

        let yaw_rad = yaw * (std::f32::consts::PI / 180.0);
        let dir_vec = Vector3::new(f64::from(yaw_rad.sin()), vel.y, -f64::from(yaw_rad.cos()));
        let dir = if dir_vec.length_squared() > 1e-12 {
            dir_vec.normalize()
        } else {
            Vector3::new(0.0, 0.0, 0.0)
        };

        let facing = ((dir.dot(&aim) as f32 + 0.5) / 1.5).max(0.0);
        if xdd.abs() > 1.0E-5 || zdd.abs() > 1.0E-5 {
            let y_rot_d =
                wrap_degrees(180.0 - (xdd.atan2(zdd).to_degrees() as f32) - yaw).clamp(-50.0, 50.0);
            let mut y_rot_a = self
                .yaw_rot_accel
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *y_rot_a *= 0.8;
            *y_rot_a += y_rot_d * phase.yaw_acceleration(self);
            entity.yaw.store(yaw + *y_rot_a * 0.1);
        }

        let span = (2.0 / (dist_sq + 1.0)) as f32;
        self.move_relative(
            0.06 * (facing * span + (1.0 - span)),
            Vector3::new(0.0, 0.0, -1.0),
        );

        let in_wall = *self
            .in_wall
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let velocity = entity.velocity.load();
        entity.move_entity(self, if in_wall { velocity * 0.8 } else { velocity });

        let velocity = entity.velocity.load();
        let moving_dir = if velocity.length_squared() > 1e-12 {
            velocity.normalize()
        } else {
            Vector3::new(0.0, 0.0, 0.0)
        };
        let slide = 0.8 + 0.15 * (moving_dir.dot(&dir) + 1.0) / 2.0;
        entity.velocity.store(Vector3::new(
            velocity.x * slide,
            velocity.y * 0.91,
            velocity.z * slide,
        ));
    }

    fn update_flap_time(&self) {
        let sitting = self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_sitting_or_hovering();
        let in_wall = *self
            .in_wall
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut flap = self
            .flap_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut o_flap = self
            .o_flap_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        *o_flap = *flap;
        *flap += if sitting {
            0.1
        } else if in_wall {
            FLAP_SPEED * 0.5
        } else {
            FLAP_SPEED
        };
        if *flap > std::f32::consts::TAU {
            *flap -= std::f32::consts::TAU;
        }
    }

    /// Vanilla plays the dragon's ambient growl and wing-flap sounds on the *client*
    /// (`EnderDragon.aiStep` / `processFlappingMovement` are guarded by `isClientSide`),
    /// driven by the client's own copy of the dragon and its synced phase. The server only
    /// keeps the timer so the NBT-visible state stays consistent; playing the sound here as
    /// well made every growl play twice, the server copy at 4x vanilla volume.
    fn tick_growl(&self) {
        if self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_sitting_or_hovering()
        {
            return;
        }
        let mut t = self
            .growl_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *t > 0 {
            *t -= 1;
        } else {
            *t = GROWL_COOLDOWN_BASE + rand::random_range(0..200);
        }
    }

    /// Vanilla `EnderDragon#aiStep` contact rules: the wings knock back (and
    /// hurt) entities inside their inflated boxes, and the head and neck hurt
    /// entities inside theirs. The 16x8 main box is NOT used for contact.
    fn handle_player_collisions(&self) {
        let world = self.mob_entity.living_entity.entity.world.load();

        let body_bbox = self.parts[2].entity.bounding_box.load();
        let xm = f64::midpoint(body_bbox.min.x, body_bbox.max.x);
        let zm = f64::midpoint(body_bbox.min.z, body_bbox.max.z);

        let wing_zones = [6usize, 7usize].map(|i| {
            self.parts[i]
                .entity
                .bounding_box
                .load()
                .expand(4.0, 2.0, 4.0)
                .shift(Vector3::new(0.0, -2.0, 0.0))
        });
        let head_zones =
            [0usize, 1usize].map(|i| self.parts[i].entity.bounding_box.load().expand_all(1.0));

        for player in world.players.load().iter() {
            if matches!(
                player.gamemode.load(),
                GameMode::Creative | GameMode::Spectator
            ) {
                continue;
            }
            let player_bbox = player.living_entity.entity.bounding_box.load();
            let wing_hit = wing_zones.iter().any(|z| z.intersects(&player_bbox));
            let head_hit = head_zones.iter().any(|z| z.intersects(&player_bbox));
            if !wing_hit && !head_hit {
                continue;
            }

            if wing_hit {
                let player_pos = player.get_entity().pos.load();
                let xd = player_pos.x - xm;
                let zd = player_pos.z - zm;
                let dd = (xd * xd + zd * zd).max(0.1);
                player.living_entity.entity.apply_knockback(
                    4.0,
                    xd / dd,
                    zd / dd,
                    Some(&self.mob_entity.living_entity.entity),
                );
                player.get_entity().send_velocity();
            }

            let is_sitting = self
                .phase
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_sitting_or_hovering();
            // On Peaceful the Ender Dragon still knocks players back but
            // deals no contact damage.
            if !is_sitting
                && world.level_info.load().difficulty != rocketmc_util::Difficulty::Peaceful
            {
                // Attribute the hit to the dragon (source + cause) so the
                // death message reads "<player> was slain by Ender Dragon".
                player.damage_with_context(
                    &**player as &dyn EntityBase,
                    if head_hit {
                        HEAD_CONTACT_DAMAGE
                    } else {
                        BODY_CONTACT_DAMAGE
                    },
                    DamageType::MOB_ATTACK,
                    None,
                    Some(self as &dyn EntityBase),
                    Some(self as &dyn EntityBase),
                );
            }
        }
    }

    /// Clears the beam on a crystal that was healing the dragon. The beam is
    /// drawn from the crystal's synced `BEAM_TARGET`, so dropping the crystal
    /// without resetting it leaves the line frozen at the dragon's last
    /// position.
    fn clear_crystal_beam(crystal: &Arc<dyn EntityBase>) {
        if let Some(end_crystal) = crystal
            .cast_any()
            .downcast_ref::<crate::entity::decoration::end_crystal::EndCrystalEntity>(
        ) {
            end_crystal.set_beam_target(None);
        }
    }

    /// Drops the current healing crystal and clears its beam.
    fn release_healing_crystal(&self) {
        let crystal = self
            .healing_crystal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(crystal) = crystal {
            Self::clear_crystal_beam(&crystal);
        }
        self.crystal_heal_ticks.store(0, Ordering::Relaxed);
    }

    fn tick_crystal_healing(&self) {
        let world = self.mob_entity.living_entity.entity.world.load();
        let entity = &self.mob_entity.living_entity.entity;

        // The dying dragon stops healing (vanilla `!isDeadOrDying()` gate).
        let phase_type: EnderDragonPhase = *self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if phase_type == EnderDragonPhase::Dying {
            self.release_healing_crystal();
            return;
        }

        let pos = entity.pos.load();

        {
            let mut healing = self
                .healing_crystal
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            if let Some(crystal) = healing.as_ref() {
                if crystal.get_entity().is_removed() {
                    // Vanilla: destroying the crystal that is actively healing
                    // the dragon deals 10 explosion damage to it.
                    healing.take();
                    let caller: &dyn EntityBase = self;
                    entity.damage(caller, CRYSTAL_DESTRUCTION_DAMAGE, DamageType::EXPLOSION);
                    self.crystal_heal_ticks.store(0, Ordering::Relaxed);
                    return;
                }
                let crystal_pos = crystal.get_entity().pos.load();
                if pos.distance_squared(crystal_pos) > CRYSTAL_HEAL_RANGE_SQ {
                    // Out of range: drop the beam (and reset the crystal's
                    // BEAM_TARGET so the line does not stay stuck) and look
                    // for a new crystal.
                    Self::clear_crystal_beam(crystal);
                    healing.take();
                    self.crystal_heal_ticks.store(0, Ordering::Relaxed);
                } else {
                    // Keep beaming: the client draws the white beam from the
                    // crystal to the dragon via the crystal's BEAM_TARGET.
                    if let Some(end_crystal) = crystal
                        .cast_any()
                        .downcast_ref::<crate::entity::decoration::end_crystal::EndCrystalEntity>(
                    ) {
                        end_crystal.set_beam_target(Some(BlockPos::floored_v(pos)));
                    }
                    let ticks = self.crystal_heal_ticks.fetch_add(1, Ordering::Relaxed) + 1;
                    if ticks >= CRYSTAL_HEAL_INTERVAL {
                        self.crystal_heal_ticks.store(0, Ordering::Relaxed);
                        let living = &self.mob_entity.living_entity;
                        if living.health.load() < living.get_max_health() {
                            living.heal(1.0);
                        }
                    }
                    return;
                }
            }

            // No (valid) crystal: scan for the nearest one within 32 blocks (vanilla range).
            let mut nearest_crystal = None;
            let mut min_dist_sq = CRYSTAL_HEAL_RANGE_SQ;
            for candidate in world.entities.load().iter() {
                if candidate.get_entity().entity_type == &EntityType::END_CRYSTAL {
                    let crystal_pos = candidate.get_entity().pos.load();
                    let dist_sq = pos.distance_squared(crystal_pos);
                    if dist_sq < min_dist_sq {
                        min_dist_sq = dist_sq;
                        nearest_crystal = Some(candidate.clone());
                    }
                }
            }
            if nearest_crystal.is_some() {
                self.crystal_heal_ticks.store(0, Ordering::Relaxed);
            }
            *healing = nearest_crystal;
        }
    }

    fn tick_block_breaking(&self) {
        let phase_type = *self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if phase_type.suppresses_block_breaking() {
            return;
        }

        let world = self.mob_entity.living_entity.entity.world.load();
        // Vanilla `destroyNearbyBlocks` is gated on mob griefing.
        if !world.level_info.load().game_rules.mob_griefing {
            return;
        }

        // The purge volume was carving one block too low (pits below the
        // dragon's flight level); shift the whole box up by one block.
        let bbox = self
            .mob_entity
            .living_entity
            .entity
            .bounding_box
            .load()
            .shift(Vector3::new(0.0, 1.0, 0.0));

        let min = bbox.min_block_pos();
        let max = bbox.max_block_pos();

        // Vanilla `EnderDragon.checkWalls`: `dragon_transparent` blocks (light, fire) are
        // ignored; `dragon_immune` blocks (obsidian, bedrock, end stone, iron bars,
        // crying obsidian, barriers, command blocks, reinforced deepslate, ...) are never
        // removed and make the dragon count as "in a wall"; everything else is removed.
        // The dragon has no block collision (`noPhysics`), so it flies through immune
        // blocks such as the obsidian pillars; being inside one only slows it down.
        let mut in_wall = false;
        for pos in BlockPos::iterate(min, max) {
            let state = world.get_block_state(&pos);
            // Skip the ~2000 air positions per tick before the expensive
            // block write path.
            if state.is_air() {
                continue;
            }
            let block = world.get_block(&pos);
            if block.has_tag(&tag::Block::MINECRAFT_DRAGON_TRANSPARENT) {
                continue;
            }
            if block.has_tag(&tag::Block::MINECRAFT_DRAGON_IMMUNE) {
                in_wall = true;
            } else {
                world.set_block_state(&pos, BlockStateId::AIR, BlockFlags::NOTIFY_ALL);
            }
        }
        // Shared `in_wall` flag: slows the dragon and halves the wing-flap speed
        // (consumed by `move` and `update_flap_time`).
        *self
            .in_wall
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = in_wall;
    }

    fn tick_parts(&self) {
        let history = self
            .flight_history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let p5 = history.get(5);
        let p10 = history.get(10);
        let p0 = history.get(0);

        let tilt = (p5.y - p10.y) as f32 * 10.0 * (std::f32::consts::PI / 180.0);
        let cc_tilt = tilt.cos() as f64;
        let ss_tilt = tilt.sin() as f64;

        let yaw = self.mob_entity.living_entity.entity.yaw.load();
        let rot1 = yaw * (std::f32::consts::PI / 180.0);
        let ss1 = rot1.sin() as f64;
        let cc1 = rot1.cos() as f64;

        let pos = self.mob_entity.living_entity.entity.pos.load();

        // Body
        self.parts[2]
            .entity
            .set_pos(Vector3::new(pos.x + ss1 * 0.5, pos.y, pos.z - cc1 * 0.5));

        // Wings
        self.parts[6].entity.set_pos(Vector3::new(
            pos.x + cc1 * 4.5,
            pos.y + 2.0,
            pos.z + ss1 * 4.5,
        ));
        self.parts[7].entity.set_pos(Vector3::new(
            pos.x - cc1 * 4.5,
            pos.y + 2.0,
            pos.z - ss1 * 4.5,
        ));

        let head_y_offset = if self
            .phase
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_sitting_or_hovering()
        {
            -1.0
        } else {
            p5.y - p0.y
        };

        let yaw_accel = *self
            .yaw_rot_accel
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let rot2 = (yaw - yaw_accel * 0.01) * (std::f32::consts::PI / 180.0);
        let ss2 = rot2.sin() as f64;
        let cc2 = rot2.cos() as f64;

        // Head & Neck
        self.parts[0].entity.set_pos(Vector3::new(
            pos.x + ss2 * 6.5 * cc_tilt,
            pos.y + head_y_offset + ss_tilt * 6.5,
            pos.z - cc2 * 6.5 * cc_tilt,
        ));
        self.parts[1].entity.set_pos(Vector3::new(
            pos.x + ss2 * 5.5 * cc_tilt,
            pos.y + head_y_offset + ss_tilt * 5.5,
            pos.z - cc2 * 5.5 * cc_tilt,
        ));

        // Tails
        for i in 0..3 {
            let pi = history.get(12 + i * 2);
            let rot = yaw * (std::f32::consts::PI / 180.0)
                + (pi.y_rot - p5.y_rot).rem_euclid(360.0).to_radians();
            let ss = rot.sin() as f64;
            let cc = rot.cos() as f64;
            let dd = (i + 1) as f64 * 2.0;

            self.parts[3 + i as usize].entity.set_pos(Vector3::new(
                pos.x - (ss1 * 1.5 + ss * dd) * cc_tilt,
                pos.y + (pi.y - p5.y) - (dd + 1.5) * ss_tilt + 1.5,
                pos.z + (cc1 * 1.5 + cc * dd) * cc_tilt,
            ));
        }
    }

    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    pub fn ai_step(&self) {
        let living = &self.mob_entity.living_entity;
        if living.entity.is_removed() {
            return;
        }
        living.entity.update_last_pos();
        self.ensure_nodes_initialized();
        self.update_flap_time();

        {
            let y = living.entity.pos.load().y;
            let yaw = living.entity.yaw.load();
            self.flight_history
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .record(y, yaw);
        };

        self.tick_growl();

        {
            let world = living.entity.world.load();
            if let Some(ref fight_mutex) = world.dragon_fight
                && let Ok(mut fight) = fight_mutex.lock()
            {
                let custom_name = living.entity.custom_name.load();
                fight.update_dragon(
                    &world,
                    living.entity.entity_uuid,
                    living.health.load(),
                    living.get_max_health(),
                    custom_name.as_ref().as_ref(),
                );
            }
        }

        // Vanilla `aiStep`: a dragon with no health left only runs its death
        // sequence (`updatePostDeath`); phases and crystals no longer tick.
        if living.health.load() <= 0.0 {
            self.release_healing_crystal();
            self.update_post_death();
            self.tick_parts();
            return;
        }

        self.tick_crystal_healing();
        self.track_sitting_damage();

        self.handle_player_collisions();
        self.tick_block_breaking();

        // Vanilla ticks the phase, and ticks the new one straight away when the
        // phase changed during that tick.
        let mut phase_type = self.current_phase();
        let mut phase = self.phase_manager.get_phase(phase_type);
        phase.server_tick(self);
        let after = self.current_phase();
        if after != phase_type {
            phase_type = after;
            phase = self.phase_manager.get_phase(phase_type);
            phase.server_tick(self);
        }

        if living.entity.is_removed() {
            return;
        }

        // A phase may have killed the dragon this tick (`DyingPhase` arriving).
        let target = self.phase_state().path_target;
        if let Some(target) = target {
            self.fly_toward_target(target, phase.as_ref());
        }

        self.tick_parts();
    }

    /// Vanilla `damageDuringSitting`: health lost while perched or hovering
    /// makes the dragon take off once it exceeds a quarter of its max health.
    /// Tracked per tick so melee, projectiles and explosions all count.
    fn track_sitting_damage(&self) {
        let living = &self.mob_entity.living_entity;
        let health = living.health.load();
        let last = {
            let mut guard = self
                .last_health
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let last = if *guard < 0.0 { health } else { *guard };
            *guard = health;
            last
        };
        if !self.current_phase().is_sitting_or_hovering() {
            *self
                .damage_during_sitting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = 0.0;
            return;
        }
        let lost = (last - health).max(0.0);
        let take_off = {
            let mut acc = self
                .damage_during_sitting
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *acc += lost;
            if *acc > 0.25 * living.get_max_health() {
                *acc = 0.0;
                true
            } else {
                false
            }
        };
        if take_off {
            self.set_phase(EnderDragonPhase::Takeoff);
        }
    }

    /// Vanilla `EnderDragon.tickDeath` / `updatePostDeath`: the 200-tick death
    /// sequence that runs once the dragon's health has reached 0. The dragon
    /// drifts upwards, bursts into explosions, showers experience and is
    /// finally removed, which is what ends the fight.
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    fn update_post_death(&self) {
        let entity = &self.mob_entity.living_entity.entity;
        let world = entity.world.load();
        let pos = entity.pos.load();

        let death_time = {
            let mut t = self
                .dragon_death_time
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *t += 1;
            *t
        };

        // Vanilla `globalLevelEvent(1028)`: every player in the dimension hears
        // the death roar, however far away the dragon is.
        if death_time == 1 && !entity.is_silent() {
            world.sync_global_world_event(
                rocketmc_data::world::WorldEvent::SoundDragonDeath,
                BlockPos::floored_v(pos),
                0,
            );
        }

        if death_time % 10 == 0 || (180..=200).contains(&death_time) {
            let xo = (rand::random::<f32>() - 0.5) * 8.0;
            let yo = (rand::random::<f32>() - 0.5) * 4.0;
            let zo = (rand::random::<f32>() - 0.5) * 8.0;
            world.spawn_particle(
                Vector3::new(
                    pos.x + f64::from(xo),
                    pos.y + 2.0 + f64::from(yo),
                    pos.z + f64::from(zo),
                ),
                Vector3::new(0.0, 0.0, 0.0),
                0.0,
                1,
                rocketmc_data::particle::Particle::ExplosionEmitter,
            );
        }

        let xp_total: f32 = if let Some(ref fight_mutex) = world.dragon_fight
            && !fight_mutex
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .has_previously_killed_dragon()
        {
            12000
        } else {
            500
        } as f32;

        if death_time > 150 && death_time % 5 == 0 {
            crate::entity::experience_orb::ExperienceOrbEntity::spawn(
                &world,
                pos,
                (xp_total as f32 * 0.08) as u32,
            );
        }

        // Vanilla `move(SELF, (0, 0.1, 0))`.
        entity.move_entity(self, Vector3::new(0.0, 0.1, 0.0));

        if death_time >= DEATH_TIMER_MAX {
            crate::entity::experience_orb::ExperienceOrbEntity::spawn(
                &world,
                pos,
                (xp_total as f32 * 0.2) as u32,
            );
            if let Some(ref fight_mutex) = world.dragon_fight {
                fight_mutex
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .set_dragon_killed(&world, entity.entity_uuid);
            }
            for part in &self.parts {
                part.entity.remove();
            }
            entity.remove();
        }
    }
}

impl Mob for EnderDragonEntity {
    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    /// Vanilla `EnderDragon.shouldDespawnInPeaceful`: the dragon is the one
    /// hostile mob that stays on Peaceful.
    fn should_despawn_in_peaceful(&self) -> bool {
        false
    }

    /// Vanilla `EnderDragon.checkDespawn` is empty: the dragon never despawns. It spawns at
    /// the fight origin 128 blocks up, and the player arrives on the obsidian platform about
    /// 127 blocks from it, so the default far-from-players despawn deleted the dragon the
    /// moment someone entered the End (it only came back after the fight's 1200 tick re-check).
    fn remove_when_far_away(&self, _distance_sq: f64) -> bool {
        false
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        self.ai_step();
    }

    /// The dragon flies itself in `fly_toward_target` (vanilla `aiStep` never
    /// calls `travel`). Generic travel would add a second friction pass on top
    /// of the dragon's own drag and slow it to a third of vanilla speed.
    fn travel(&self, _caller: &dyn EntityBase) -> bool {
        true
    }

    /// Vanilla `EnderDragon.tickDeath` never calls the generic experience drop;
    /// the dragon pays out its own XP during the death sequence.
    fn should_drop_experience(&self) -> bool {
        false
    }

    /// Vanilla `hurt`: a dragon that is already dying ignores all damage.
    fn pre_damage_with_context(
        &self,
        damage_type: DamageType,
        source: Option<&dyn EntityBase>,
        _cause: Option<&dyn EntityBase>,
    ) -> bool {
        if self.current_phase() == EnderDragonPhase::Dying
            || self.mob_entity.living_entity.health.load() <= 0.0
        {
            return false;
        }
        self.pre_damage(damage_type, source)
    }

    /// Vanilla `EnderDragon.hurt`: a lethal hit on a dragon that is not
    /// perched or hovering does not kill it. Its health is put back to 1 and it
    /// switches to the dying phase, flying to the podium before it really dies.
    ///
    /// The generic death handling has already run for the killing blow (kill
    /// credit, statistics, advancements, the death sound), just as vanilla's
    /// `die()` does, so the `dead` flag is cleared again here: it would
    /// otherwise block further ticking and the death sequence.
    fn on_damage(&self, _damage_type: DamageType, _source: Option<&dyn EntityBase>) {
        let living = &self.mob_entity.living_entity;
        if living.health.load() <= 0.0 && !self.current_phase().is_sitting_or_hovering() {
            living.dead.store(false, Ordering::Relaxed);
            living.set_health(1.0);
            self.set_phase(EnderDragonPhase::Dying);
        }
    }

    /// Vanilla `EnderDragon#hurt(EnderDragonPartEntity, DamageSource, float)`
    /// + `hurt(DamageSource, float)`: the part the impact point lands on
    /// decides the damage. The head takes full damage and opens the 10-tick
    /// full-damage window; every other point takes vanilla's reduced damage
    /// (`amount / 4 + min(amount, 1)`) unless the window is open, and damage
    /// dealt while perched feeds the take-off accumulator (`EnderDragonEntity::hurt`).
    ///
    /// Both routes converge here: part hits forward their part position, and
    /// projectile hits that clipped the dragon's own 16×8 box outside every
    /// part box resolve to the nearest part instead of dealing unscaled damage.
    /// Position-less calls (melee — `Player::attack` applies the part rules
    /// itself — and `/damage`) fall through to the standard pipeline unscaled.
    fn mob_hurt_server(
        &self,
        amount: f32,
        damage_type: DamageType,
        position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        cause: Option<&dyn EntityBase>,
    ) -> Option<bool> {
        let position = position?;
        let world = self.mob_entity.living_entity.entity.world.load();
        let age = world.get_world_age();

        // Nearest part to the impact point; `None` never happens in practice
        // (every part box sits inside the dragon box) but a fallback avoids
        // any surprise with stale part bounds.
        let mut best: Option<(f64, bool)> = None;
        for part in &self.parts {
            let bounds = part.entity.bounding_box.load();
            let clamped_x = position.x.clamp(bounds.min.x, bounds.max.x);
            let clamped_y = position.y.clamp(bounds.min.y, bounds.max.y);
            let clamped_z = position.z.clamp(bounds.min.z, bounds.max.z);
            let dx = clamped_x - position.x;
            let dy = clamped_y - position.y;
            let dz = clamped_z - position.z;
            let distance_sq = dx * dx + dy * dy + dz * dz;
            if best
                .as_ref()
                .is_none_or(|&(best_distance, _)| distance_sq < best_distance)
            {
                best = Some((distance_sq, part.is_head));
            }
        }
        let is_head_hit = best.is_some_and(|(_, is_head)| is_head);

        let head_window_open =
            age - self.last_head_hit_age.load(Ordering::Relaxed) <= HEAD_DAMAGE_WINDOW_TICKS;
        let scaled = if is_head_hit || head_window_open {
            amount
        } else {
            amount / 4.0 + amount.min(1.0)
        };

        // Standard Mob damage pipeline with the part-scaled amount.
        if !self.pre_damage_with_context(damage_type, source, cause) {
            return Some(false);
        }
        let scaled = self.modify_incoming_damage(scaled, damage_type);
        let damaged = self.mob_entity.living_entity.damage_with_context(
            self,
            scaled,
            damage_type,
            Some(position),
            source,
            cause,
        );
        self.post_damage_with_context(damage_type, source, cause);
        if damaged {
            if is_head_hit {
                self.last_head_hit_age
                    .store(world.get_world_age(), Ordering::Relaxed);
            }
            return Some(self.on_damage_with_context(damage_type, source, cause));
        }
        Some(damaged)
    }

    fn get_mob_gravity(&self) -> f64 {
        0.0
    }
}

pub trait Vector3Ext {
    fn distance_squared(self, other: Self) -> f64;
}

impl Vector3Ext for Vector3<f64> {
    fn distance_squared(self, other: Self) -> f64 {
        let (dx, dy, dz) = (self.x - other.x, self.y - other.y, self.z - other.z);
        dx * dx + dy * dy + dz * dz
    }
}

/// Vanilla `Mth.wrapDegrees` for `f32`.
pub(crate) const fn wrap_degrees(degrees: f32) -> f32 {
    let mut d = degrees % 360.0;
    if d >= 180.0 {
        d -= 360.0;
    }
    if d < -180.0 {
        d += 360.0;
    }
    d
}

#[cfg(test)]
mod path_tests {
    use super::{DragonNode, NODE_COUNT, find_path};

    /// Nodes on a line so path positions identify node indices.
    fn nodes() -> [Option<DragonNode>; NODE_COUNT] {
        let mut nodes = [None; NODE_COUNT];
        for (i, slot) in nodes.iter_mut().enumerate() {
            *slot = Some(DragonNode::new(i as f64 * 10.0, 80.0, 0.0));
        }
        nodes
    }

    #[test]
    fn path_reaches_target_and_appends_final_node() {
        let final_node = DragonNode::new(999.0, 70.0, 5.0);
        let mut path = find_path(&nodes(), 0, 7, Some(final_node), 0).expect("path");
        // The final node is the last waypoint.
        let mut last = None;
        while !path.is_finished() {
            last = path.current_node();
            path.next();
        }
        let last = last.expect("non-empty path");
        assert!((last.x - 999.0).abs() < f64::EPSILON);
    }

    #[test]
    fn path_stays_on_the_inner_rings_when_restricted() {
        // With every crystal gone the dragon may only use nodes 12..24.
        let mut path = find_path(&nodes(), 12, 19, None, 12).expect("path");
        while !path.is_finished() {
            let node = path.current_node().expect("node");
            assert!(node.x >= 120.0, "left the inner rings at x={}", node.x);
            path.next();
        }
    }

    #[test]
    fn start_equals_target_is_a_single_node_path() {
        let mut path = find_path(&nodes(), 14, 14, None, 0).expect("path");
        assert!(!path.is_finished());
        path.next();
        assert!(path.is_finished());
    }
}
