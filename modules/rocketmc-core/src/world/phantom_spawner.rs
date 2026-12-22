use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

use rand::RngExt;
use rocketmc_data::entity::EntityType;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use uuid::Uuid;

use crate::entity::mob::equipment::RegionalDifficulty;
use crate::entity::mob::spawn::{EntitySpawnReason, finalize_spawn};
use crate::entity::player::Player;
use crate::entity::player::statistics;
use crate::entity::r#type::from_type;
use crate::world::World;

/// Vanilla insomnia threshold: 3 in-game days (1 hour of play) without
/// sleeping or dying. `TimeSinceRest` only counts once it passes this floor.
const INSOMNIA_THRESHOLD_TICKS: i32 = 72000;
/// Vanilla `PhantomSpawner`: the next attempt is scheduled 1200–2400 ticks
/// (1–2 minutes) after the previous one.
const ATTEMPT_MIN_TICKS: i32 = 1200;
const ATTEMPT_MAX_TICKS: i32 = 2400;
/// Sea level: vanilla requires the player to be above Y=62.
const SEA_LEVEL: i32 = 62;
/// Vertical spawn window above the player (vanilla: 20–34 blocks overhead).
const SPAWN_MIN_Y_OFFSET: i32 = 20;
const SPAWN_MAX_Y_OFFSET: i32 = 34;
/// Horizontal Chebyshev jitter around the player (vanilla: up to 10 blocks).
const SPAWN_XZ_RANGE: i32 = 10;
/// Local-difficulty gate: vanilla requires the regional effective difficulty
/// to exceed a uniformly random value in [0, 3).
const DIFFICULTY_ROLL_MAX: i32 = 3;

/// Vanilla `PhantomSpawner`: at night (or during a thunderstorm), phantoms
/// spawn in the sky above players who have not slept for three in-game days.
/// Gated by the `spawn_phantoms` and `spawn_monsters` game rules (the
/// codebase has no separate `doInsomnia` rule).
pub struct PhantomSpawner {
    attempt_ticks: AtomicI32,
}

impl Default for PhantomSpawner {
    fn default() -> Self {
        Self {
            // Start mid-cycle so the first attempt does not fire immediately.
            attempt_ticks: AtomicI32::new(ATTEMPT_MIN_TICKS),
        }
    }
}

impl PhantomSpawner {
    pub fn tick(&self, world: &Arc<World>) {
        let info = world.level_info.load();
        if !info.game_rules.spawn_phantoms || !info.game_rules.spawn_monsters {
            return;
        }
        // Night or thunderstorm, like vanilla.
        if world.get_time_of_day() % 24000 < 12000 && !world.is_thundering() {
            return;
        }
        if self.attempt_ticks.fetch_sub(1, Relaxed) - 1 > 0 {
            return;
        }

        let mut rng = rand::rng();
        self.attempt_ticks.store(
            rng.random_range(ATTEMPT_MIN_TICKS..=ATTEMPT_MAX_TICKS),
            Relaxed,
        );

        for player in world.players.load().iter() {
            // Vanilla MC-145177: spectators are skipped, creative counts.
            if player.gamemode.load() == rocketmc_util::GameMode::Spectator
                || !player.living_entity.entity.is_alive()
            {
                continue;
            }
            let player_block = player.living_entity.entity.block_pos.load();
            // Above sea level with nothing blocking the sky overhead.
            if player_block.0.y <= SEA_LEVEL {
                continue;
            }
            if !world.can_see_sky(&player_block) {
                continue;
            }
            let insomnia = player.get_custom_stat(statistics::CustomStatistic::TimeSinceRest);
            if insomnia < INSOMNIA_THRESHOLD_TICKS {
                continue;
            }
            // Vanilla: attempt succeeds with probability (x − 72000) / x.
            if rng.random_range(0..insomnia) < INSOMNIA_THRESHOLD_TICKS {
                continue;
            }
            let player_pos = player.living_entity.entity.pos.load();
            let local_difficulty = RegionalDifficulty::at(world, player_pos);
            if local_difficulty.base_difficulty == rocketmc_util::Difficulty::Peaceful
                || local_difficulty.effective_difficulty
                    <= rng.random_range(0.0f32..DIFFICULTY_ROLL_MAX as f32)
            {
                continue;
            }
            Self::spawn_group(
                world,
                player,
                &mut rng,
                i32::from(local_difficulty.base_difficulty as u8),
            );
        }
    }

    fn spawn_group(
        world: &Arc<World>,
        player: &Player,
        rng: &mut impl rand::Rng,
        difficulty_id: i32,
    ) {
        let player_pos = player.living_entity.entity.block_pos.load();

        for _ in 0..8 {
            let x = player_pos.0.x + rng.random_range(-SPAWN_XZ_RANGE..=SPAWN_XZ_RANGE);
            let z = player_pos.0.z + rng.random_range(-SPAWN_XZ_RANGE..=SPAWN_XZ_RANGE);
            let y = player_pos.0.y + rng.random_range(SPAWN_MIN_Y_OFFSET..=SPAWN_MAX_Y_OFFSET);
            let spawn_pos = BlockPos::new(x, y, z);
            // Vanilla: a group attempts to spawn 20–34 blocks overhead; the
            // spot itself must be free (indoor cavities count).
            if !world.get_block_state(&spawn_pos).is_full_cube() {
                let count = rng.random_range(1..=(difficulty_id + 1));
                for _ in 0..count {
                    let offset_x = rng.random_range(-2..=2);
                    let offset_z = rng.random_range(-2..=2);
                    let pos =
                        BlockPos::new(x + offset_x, y + rng.random_range(0..=2), z + offset_z);
                    let spawn_vector = Vector3::new(
                        f64::from(pos.0.x) + 0.5,
                        f64::from(pos.0.y),
                        f64::from(pos.0.z) + 0.5,
                    );
                    let phantom =
                        from_type(&EntityType::PHANTOM, spawn_vector, world, Uuid::new_v4());
                    let yaw = rng.random::<f32>() * 360.0;
                    phantom.get_entity().set_rotation(yaw, 0.0);
                    finalize_spawn(&phantom, world, EntitySpawnReason::Event, None);
                    world.spawn_entity(phantom);
                }
                return;
            }
        }
    }
}
