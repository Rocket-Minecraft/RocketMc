use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

use rand::RngExt;
use rocketmc_data::entity::EntityType;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::chunk::ChunkHeightmapType;
use uuid::Uuid;

use crate::entity::mob::raider::create_ominous_banner;
use crate::entity::mob::spawn::{EntitySpawnReason, finalize_spawn};
use crate::entity::player::Player;
use crate::entity::r#type::{check_spawn_rules, from_type};
use crate::world::World;
use rocketmc_data::data_component_impl::EquipmentSlot;

/// Vanilla `PatrolSpawner`: the next patrol attempt is scheduled 12000 ticks
/// (10 minutes) plus up to another 12000 ticks after the previous one.
const SPAWN_DELAY_MIN_TICKS: i32 = 12000;
const SPAWN_DELAY_EXTRA_MAX_TICKS: i32 = 12000;
/// Vanilla: each eligible player passes a 1-in-5 gate per attempt.
const PLAYER_CHANCE_ONE_IN: i32 = 5;
/// Vanilla `Mth.randomBetweenInclusive(random, 20, 40)`: horizontal distance
/// from the player.
const MIN_DISTANCE: i32 = 20;
const MAX_DISTANCE: i32 = 40;
/// Number of pillagers in a patrol group.
const GROUP_MIN: i32 = 2;
const GROUP_MAX: i32 = 5;
/// Vanilla: `random.nextBoolean()` decides whether the patrol gets a captain.
const LEADER_CHANCE: f32 = 0.5;
/// Small horizontal jitter for group members around the patrol position.
const MEMBER_JITTER: i32 = 3;

/// Vanilla `PatrolSpawner`: periodically spawns pillager patrols (2-5
/// pillagers, possibly led by a captain carrying an ominous banner) near
/// players at night. Gated by the `spawn_patrols` game rule.
pub struct PatrolSpawner {
    spawn_delay: AtomicI32,
}

impl Default for PatrolSpawner {
    fn default() -> Self {
        Self {
            spawn_delay: AtomicI32::new(SPAWN_DELAY_MIN_TICKS),
        }
    }
}

impl PatrolSpawner {
    pub fn tick(&self, world: &Arc<World>) {
        let info = world.level_info.load();
        if !info.game_rules.spawn_patrols {
            return;
        }
        if info.difficulty == rocketmc_util::Difficulty::Peaceful {
            // Vanilla gates patrols behind `spawnEnemies`.
            return;
        }
        if self.spawn_delay.fetch_sub(1, Relaxed) - 1 > 0 {
            return;
        }

        let mut rng = rand::rng();
        self.spawn_delay.store(
            SPAWN_DELAY_MIN_TICKS + rng.random_range(0..=SPAWN_DELAY_EXTRA_MAX_TICKS),
            Relaxed,
        );

        let mut patrols_spawned = 0;
        for player in world.players.load().iter() {
            if player.gamemode.load() == rocketmc_util::GameMode::Spectator
                || !player.living_entity.entity.is_alive()
            {
                continue;
            }
            // Later players in the list are increasingly skipped, like vanilla
            // `random.nextInt(5) < patrolsSpawned`.
            if rng.random_range(0..PLAYER_CHANCE_ONE_IN) < patrols_spawned {
                continue;
            }
            if self.spawn_patrol(world, player, &mut rng) {
                patrols_spawned += 1;
            }
        }
    }

    fn spawn_patrol(&self, world: &Arc<World>, player: &Player, rng: &mut impl rand::Rng) -> bool {
        let player_pos = player.living_entity.entity.block_pos.load();

        // Random direction at 20-40 blocks distance from the player.
        let angle = rng.random::<f32>() * std::f32::consts::TAU;
        let distance = rng.random_range(MIN_DISTANCE..=MAX_DISTANCE) as f32;
        let x = (f64::from(player_pos.0.x) + f64::from(angle.cos() * distance)).floor() as i32;
        let z = (f64::from(player_pos.0.z) + f64::from(angle.sin() * distance)).floor() as i32;
        let surface = world.get_heightmap_height(ChunkHeightmapType::MotionBlockingNoLeaves, x, z);
        let patrol_pos = BlockPos::new(x, surface, z);

        // 26.x environment attribute: the time window in which pillager
        // patrols may spawn (night in the overworld).
        if !world.can_pillager_patrol_spawn(&patrol_pos) {
            return false;
        }
        if !check_spawn_rules(
            &EntityType::PILLAGER,
            world,
            &patrol_pos,
            world.is_thundering(),
            EntitySpawnReason::Patrol,
        ) {
            return false;
        }

        let count = rng.random_range(GROUP_MIN..=GROUP_MAX);
        let mut leader_chosen = false;
        let wants_leader = rng.random::<f32>() < LEADER_CHANCE;
        let mut spawned_any = false;

        for i in 0..count {
            let offset_x = if i == 0 {
                0
            } else {
                rng.random_range(-MEMBER_JITTER..=MEMBER_JITTER)
            };
            let offset_z = if i == 0 {
                0
            } else {
                rng.random_range(-MEMBER_JITTER..=MEMBER_JITTER)
            };
            let member_pos = BlockPos::new(
                patrol_pos.0.x + offset_x,
                patrol_pos.0.y,
                patrol_pos.0.z + offset_z,
            );
            let member_surface = world.get_heightmap_height(
                ChunkHeightmapType::MotionBlockingNoLeaves,
                member_pos.0.x,
                member_pos.0.z,
            );
            let spawn_pos = BlockPos::new(member_pos.0.x, member_surface, member_pos.0.z);
            let spawn_vector = Vector3::new(
                f64::from(spawn_pos.0.x) + 0.5,
                f64::from(spawn_pos.0.y),
                f64::from(spawn_pos.0.z) + 0.5,
            );

            let pillager = from_type(&EntityType::PILLAGER, spawn_vector, world, Uuid::new_v4());
            let yaw = rng.random::<f32>() * 360.0;
            pillager.get_entity().set_rotation(yaw, 0.0);
            finalize_spawn(&pillager, world, EntitySpawnReason::Patrol, None);

            if let Some(mob) = pillager.get_mob()
                && let Some(patrol) = mob.as_patrolling_monster()
            {
                patrol.set_patrolling(true);
                if wants_leader && !leader_chosen && patrol.can_be_leader() {
                    patrol.set_patrol_leader(true);
                    leader_chosen = true;
                    let banner = create_ominous_banner();
                    let living = &mob.get_mob_entity().living_entity;
                    if let Ok(mut equipment) = living.entity_equipment.try_lock() {
                        equipment.put(&EquipmentSlot::HEAD, banner.clone());
                        drop(equipment);
                        living.send_equipment_changes(&[(EquipmentSlot::HEAD, banner)]);
                    }
                }
            }

            world.spawn_entity(pillager);
            spawned_any = true;
        }

        spawned_any
    }
}
