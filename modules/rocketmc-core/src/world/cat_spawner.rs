use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

use rand::RngExt;
use rand::seq::IndexedRandom;
use rocketmc_data::entity::EntityType;
use rocketmc_data::poi_type::PoiType;
use rocketmc_util::math::boundingbox::BoundingBox;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::chunk::ChunkHeightmapType;
use rocketmc_world::poi::Occupancy;
use uuid::Uuid;

use crate::entity::mob::spawn::{EntitySpawnReason, finalize_spawn};
use crate::entity::player::Player;
use crate::entity::r#type::from_type;
use crate::world::World;
use crate::world::natural_spawner::is_spawn_position_ok;

/// Attempt cadence; vanilla runs the cat spawner every tick but heavily
/// chance-gates it, which nets out to roughly one attempt per minute.
const ATTEMPT_DELAY_TICKS: i32 = 1200;
/// Vanilla: each eligible player passes a 1-in-10 gate per attempt.
const PLAYER_CHANCE_ONE_IN: i32 = 10;
/// Radius around the player to look for a village meeting point.
const SEARCH_RADIUS: i32 = 48;
/// Vanilla cap: at most 10 cats per village.
const MAX_CATS_PER_VILLAGE: usize = 10;
/// Radius around the meeting point to count existing cats.
const CAT_COUNT_RADIUS: i32 = 48;
/// Random spawn offset from the meeting point.
const SPAWN_RADIUS: i32 = 16;

/// Vanilla `CatSpawner`: spawns stray cats near village meeting points, up to
/// 10 cats per village.
pub struct CatSpawner {
    tick_delay: AtomicI32,
}

impl Default for CatSpawner {
    fn default() -> Self {
        Self {
            tick_delay: AtomicI32::new(ATTEMPT_DELAY_TICKS),
        }
    }
}

impl CatSpawner {
    pub fn tick(&self, world: &Arc<World>) {
        if self.tick_delay.fetch_sub(1, Relaxed) - 1 > 0 {
            return;
        }
        self.tick_delay.store(ATTEMPT_DELAY_TICKS, Relaxed);

        let mut rng = rand::rng();
        let players: Vec<_> = world
            .players
            .load()
            .iter()
            .filter(|player| {
                player.gamemode.load() != rocketmc_util::GameMode::Spectator
                    && player.living_entity.entity.is_alive()
            })
            .cloned()
            .collect();
        let Some(player) = players.choose(&mut rng) else {
            return;
        };

        if rng.random_range(0..PLAYER_CHANCE_ONE_IN) != 0 {
            return;
        }
        self.spawn_cat(world, player, &mut rng);
    }

    fn spawn_cat(&self, world: &Arc<World>, player: &Player, rng: &mut impl rand::Rng) -> bool {
        let player_pos = player.living_entity.entity.block_pos.load();
        let Some(meeting_point) = Self::find_meeting_point(world, player_pos) else {
            return false;
        };
        if Self::count_cats_near(world, meeting_point) >= MAX_CATS_PER_VILLAGE {
            return false;
        }

        let Some(spawn_pos) = Self::find_spawn_position_near(world, meeting_point, rng) else {
            return false;
        };

        let spawn_vector = Vector3::new(
            f64::from(spawn_pos.0.x) + 0.5,
            f64::from(spawn_pos.0.y),
            f64::from(spawn_pos.0.z) + 0.5,
        );
        let cat = from_type(&EntityType::CAT, spawn_vector, world, Uuid::new_v4());
        let yaw = rng.random::<f32>() * 360.0;
        cat.get_entity().set_rotation(yaw, 0.0);
        // The cat's own `finalize_spawn` picks a variant (including black cats
        // on bright full moons).
        finalize_spawn(&cat, world, EntitySpawnReason::Natural, None);
        world.spawn_entity(cat);
        true
    }

    fn find_meeting_point(world: &World, center: BlockPos) -> Option<BlockPos> {
        let mut storage = world
            .portal_poi
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (_, pos) = storage.find_closest_with_type(
            &|poi_type| poi_type == PoiType::Meeting,
            center,
            SEARCH_RADIUS,
            Occupancy::IsOccupied,
        )?;
        Some(pos)
    }

    fn count_cats_near(world: &World, center: BlockPos) -> usize {
        let mut entities = Vec::new();
        let half = f64::from(CAT_COUNT_RADIUS);
        world.extend_entities_in_box_where(
            &mut entities,
            usize::MAX,
            BoundingBox::new(
                Vector3::new(
                    f64::from(center.0.x) - half,
                    f64::from(center.0.y) - half,
                    f64::from(center.0.z) - half,
                ),
                Vector3::new(
                    f64::from(center.0.x) + half,
                    f64::from(center.0.y) + half,
                    f64::from(center.0.z) + half,
                ),
            ),
            |entity| entity.get_entity().entity_type == &EntityType::CAT,
        );
        entities.len()
    }

    fn find_spawn_position_near(
        world: &Arc<World>,
        reference_pos: BlockPos,
        rng: &mut impl rand::Rng,
    ) -> Option<BlockPos> {
        for _ in 0..10 {
            let x = reference_pos.0.x + rng.random_range(0..SPAWN_RADIUS * 2) - SPAWN_RADIUS;
            let z = reference_pos.0.z + rng.random_range(0..SPAWN_RADIUS * 2) - SPAWN_RADIUS;
            let y =
                world.get_heightmap_height(ChunkHeightmapType::MotionBlockingNoLeaves, x, z) + 1;
            let spawn_pos = BlockPos::new(x, y, z);
            if is_spawn_position_ok(world, &spawn_pos, &EntityType::CAT) {
                return Some(spawn_pos);
            }
        }
        None
    }
}
