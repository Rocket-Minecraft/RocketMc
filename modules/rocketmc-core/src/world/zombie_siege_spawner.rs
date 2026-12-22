use std::sync::{Arc, Mutex};

use rand::RngExt;
use rocketmc_data::entity::EntityType;
use rocketmc_data::tag::{Taggable, WorldgenBiome};
use rocketmc_util::GameMode;
use rocketmc_util::math::{position::BlockPos, vector3::Vector3};
use rocketmc_world::chunk::ChunkHeightmapType;
use uuid::Uuid;

use crate::entity::mob::spawn::{EntitySpawnReason, finalize_spawn};
use crate::entity::r#type::{check_spawn_rules, from_type};
use crate::net::ClientPlatform;
use crate::world::World;
use crate::world::natural_spawner::is_spawn_position_ok;

const SIEGE_START_TIME: i64 = 18_000;
const START_CHANCE_ONE_IN: i32 = 10;
const SIEGE_ZOMBIES: u8 = 20;
const SIEGE_SPAWN_INTERVAL_TICKS: u8 = 3;
const START_SEARCH_ATTEMPTS: usize = 10;
const SPAWN_POSITION_ATTEMPTS: usize = 10;
const START_SEARCH_RADIUS: f64 = 32.0;
const SPAWN_POSITION_RADIUS: i32 = 8;

struct ActiveSiege {
    center: BlockPos,
    remaining: u8,
    delay: u8,
}

enum SiegeState {
    Idle,
    Attempting,
    Active(ActiveSiege),
}

/// Java-edition midnight village zombie siege scheduler. This event was
/// removed from Bedrock Edition, so only Java-connected players can trigger it.
pub struct ZombieSiegeSpawner {
    state: Mutex<SiegeState>,
}

impl Default for ZombieSiegeSpawner {
    fn default() -> Self {
        Self {
            state: Mutex::new(SiegeState::Idle),
        }
    }
}

impl ZombieSiegeSpawner {
    pub fn tick(&self, world: &Arc<World>) {
        let info = world.level_info.load();
        if info.difficulty == rocketmc_util::Difficulty::Peaceful {
            *self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = SiegeState::Idle;
            return;
        }
        if !info.game_rules.spawn_monsters {
            // Match vanilla: disabling spawnMonsters pauses, rather than
            // resetting, an already-selected or active siege.
            return;
        }

        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if matches!(&*state, SiegeState::Active(_)) {
            Self::tick_active_siege(world, &mut state);
            return;
        }

        if matches!(&*state, SiegeState::Idle) {
            if world.get_time_of_day().rem_euclid(24_000) != SIEGE_START_TIME {
                return;
            }
            let mut rng = rand::rng();
            if rng.random_range(0..START_CHANCE_ONE_IN) != 0 {
                return;
            }
            *state = SiegeState::Attempting;
        }

        // Vanilla aborts the pending attempt when daylight reaches sky light
        // 12. Weather dims the sky and therefore naturally delays this cutoff.
        if world.get_sky_darken() <= 3 {
            *state = SiegeState::Idle;
            return;
        }

        let mut rng = rand::rng();
        for player in world.players.load().iter() {
            // Zombie sieges are Java Edition only; Bedrock clients must not
            // start an event that their edition does not implement.
            if !matches!(player.client.as_ref(), ClientPlatform::Java(_))
                || player.gamemode.load() == GameMode::Spectator
                || !player.living_entity.entity.is_alive()
            {
                continue;
            }

            let player_pos = player.living_entity.entity.block_pos.load();
            if !world.is_village(&player_pos)
                || world
                    .get_biome(&player_pos)
                    .has_tag(&WorldgenBiome::MINECRAFT_WITHOUT_ZOMBIE_SIEGES)
            {
                continue;
            }

            if let Some(center) = Self::find_siege_center(world, &player_pos, &mut rng) {
                *state = SiegeState::Active(ActiveSiege {
                    center,
                    remaining: SIEGE_ZOMBIES,
                    delay: 0,
                });
                Self::tick_active_siege(world, &mut state);
                return;
            }
        }
        // No eligible center this tick: remain in Attempting and retry next tick.
    }

    fn tick_active_siege(world: &Arc<World>, state: &mut SiegeState) {
        let should_finish = {
            let SiegeState::Active(siege) = state else {
                return;
            };
            if siege.delay > 0 {
                siege.delay -= 1;
                if siege.delay > 0 {
                    return;
                }
            }

            let mut rng = rand::rng();
            // Each of the twenty three-tick slots is consumed even when all
            // ten local spawn-position attempts fail; vanilla does not retry a slot.
            Self::spawn_one(world, siege.center, &mut rng);
            siege.remaining -= 1;
            if siege.remaining == 0 {
                true
            } else {
                siege.delay = SIEGE_SPAWN_INTERVAL_TICKS;
                false
            }
        };
        if should_finish {
            *state = SiegeState::Idle;
        }
    }

    fn find_siege_center(
        world: &Arc<World>,
        player_pos: &BlockPos,
        rng: &mut impl rand::Rng,
    ) -> Option<BlockPos> {
        for _ in 0..START_SEARCH_ATTEMPTS {
            let angle = rng.random_range(0.0..std::f64::consts::TAU);
            let x = (f64::from(player_pos.0.x) + angle.cos() * START_SEARCH_RADIUS).floor() as i32;
            let z = (f64::from(player_pos.0.z) + angle.sin() * START_SEARCH_RADIUS).floor() as i32;
            let y = world.get_heightmap_height(ChunkHeightmapType::MotionBlockingNoLeaves, x, z);
            let candidate = BlockPos::new(x, y, z);
            if Self::find_valid_spawn_position(world, &candidate, rng).is_some() {
                return Some(candidate);
            }
        }
        None
    }

    fn find_valid_spawn_position(
        world: &Arc<World>,
        center: &BlockPos,
        rng: &mut impl rand::Rng,
    ) -> Option<BlockPos> {
        for _ in 0..SPAWN_POSITION_ATTEMPTS {
            let x = center.0.x + rng.random_range(-SPAWN_POSITION_RADIUS..SPAWN_POSITION_RADIUS);
            let z = center.0.z + rng.random_range(-SPAWN_POSITION_RADIUS..SPAWN_POSITION_RADIUS);
            let y = world.get_heightmap_height(ChunkHeightmapType::MotionBlockingNoLeaves, x, z);
            let pos = BlockPos::new(x, y, z);
            if !world.is_village(&pos)
                || !is_spawn_position_ok(world, &pos, &EntityType::ZOMBIE)
                || !check_spawn_rules(
                    &EntityType::ZOMBIE,
                    world,
                    &pos,
                    world.is_thundering(),
                    EntitySpawnReason::Event,
                )
                || !world.is_space_empty(EntityType::ZOMBIE.get_spawn_bounding_box(
                    f64::from(x) + 0.5,
                    f64::from(y),
                    f64::from(z) + 0.5,
                ))
            {
                continue;
            }
            return Some(pos);
        }
        None
    }

    fn spawn_one(world: &Arc<World>, center: BlockPos, rng: &mut impl rand::Rng) -> bool {
        let Some(pos) = Self::find_valid_spawn_position(world, &center, rng) else {
            return false;
        };
        let spawn_pos = Vector3::new(
            f64::from(pos.0.x) + 0.5,
            f64::from(pos.0.y),
            f64::from(pos.0.z) + 0.5,
        );
        let zombie = from_type(&EntityType::ZOMBIE, spawn_pos, world, Uuid::new_v4());
        zombie
            .get_entity()
            .set_rotation(rng.random::<f32>() * 360.0, 0.0);
        finalize_spawn(&zombie, world, EntitySpawnReason::Event, None);
        world.spawn_entity(zombie)
    }
}
