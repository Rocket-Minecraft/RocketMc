use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::vector3::Vector3;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use crate::block::{BlockBehaviour, OnNeighborUpdateArgs, PlacedArgs};
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::{self, Taggable};
use rocketmc_data::{Block, BlockStateId};
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::world::BlockFlags;

#[rocketmc_block("minecraft:sponge")]
pub struct SpongeBlock;

impl SpongeBlock {
    /// Vanilla `SpongeBlock.removeWaterBreadthFirstSearch`: a breadth-first
    /// traversal from the sponge position with `MAX_DEPTH = 6` and
    /// `MAX_COUNT = 64`. The traversal only expands through positions it
    /// accepts (the sponge itself and absorbed water blocks); non-water
    /// positions are skipped without further expansion, so water behind air
    /// gaps is not reached. Kelp, seagrass and tall seagrass inside the
    /// absorbed region are destroyed with drops like vanilla
    /// `dropResources`.
    pub fn absorb_water(world: &Arc<crate::world::World>, position: &BlockPos) -> bool {
        // (position, bfs-depth) pairs; the sponge itself is always accepted.
        let mut queue: VecDeque<(BlockPos, u32)> = VecDeque::new();
        queue.push_back((*position, 0));
        let mut visited = HashSet::new();
        visited.insert(*position);
        // Accepted node count; vanilla stops at 65 counted nodes (the sponge
        // itself plus 64 absorbed water blocks).
        let mut count = 1;
        let mut absorbed_water: Vec<BlockPos> = Vec::new();
        let mut destroyed_plants: Vec<(BlockPos, &'static Block)> = Vec::new();

        while let Some((current_pos, depth)) = queue.pop_front() {
            if depth >= Self::MAX_DEPTH {
                continue;
            }
            for direction in &[
                (1, 0, 0),
                (-1, 0, 0),
                (0, 1, 0),
                (0, -1, 0),
                (0, 0, 1),
                (0, 0, -1),
            ] {
                let next_pos = BlockPos::new(
                    current_pos.0.x + direction.0,
                    current_pos.0.y + direction.1,
                    current_pos.0.z + direction.2,
                );

                if visited.contains(&next_pos) {
                    continue;
                }
                visited.insert(next_pos);

                // Node processor: only water fluid positions are accepted.
                if !world
                    .get_fluid(&next_pos)
                    .has_tag(&tag::Fluid::MINECRAFT_WATER)
                {
                    continue;
                }

                let (block, _state) = world.get_block_and_state(&next_pos);
                if block == &Block::WATER {
                    // Vanilla: `state.getBlock() instanceof LiquidBlock` -> air.
                    count += 1;
                    absorbed_water.push(next_pos);
                    queue.push_back((next_pos, depth + 1));
                } else if block == &Block::KELP
                    || block == &Block::KELP_PLANT
                    || block == &Block::SEAGRASS
                    || block == &Block::TALL_SEAGRASS
                {
                    // Vanilla destroys kelp/seagrass inside absorbed water,
                    // dropping their resources.
                    count += 1;
                    destroyed_plants.push((next_pos, block));
                    queue.push_back((next_pos, depth + 1));
                } else {
                    // Waterlogged blocks are skipped without expansion,
                    // matching vanilla's `TraversalNodeStatus.SKIP`.
                    continue;
                }

                if count > Self::MAX_COUNT {
                    queue.clear();
                    break;
                }
            }
        }

        // Vanilla turns the sponge wet when more than the start node was
        // accepted (any absorbed water/kelp position).
        if count <= 1 {
            return false;
        }

        let mut event =
            crate::plugin::api::events::block::sponge_absorb::SpongeAbsorbEvent::new(*position);
        if let Some(server) = world.server.upgrade() {
            server.plugin_manager.fire_blocking(&server, &mut event);
        }
        if event.cancelled {
            return false;
        }

        for water_pos in &absorbed_water {
            world.set_block_state(water_pos, BlockStateId::AIR, BlockFlags::NOTIFY_ALL);
        }
        for (plant_pos, block) in &destroyed_plants {
            crate::block::drop_loot(
                world,
                block,
                plant_pos,
                false,
                &crate::world::loot::LootContextParameters::default(),
            );
            world.set_block_state(plant_pos, BlockStateId::AIR, BlockFlags::NOTIFY_ALL);
        }
        world.set_block_state(
            position,
            Block::WET_SPONGE.default_state.id,
            BlockFlags::NOTIFY_ALL,
        );

        world.play_block_sound(Sound::BlockSpongeAbsorb, SoundCategory::Blocks, *position);

        true
    }
}

impl BlockBehaviour for SpongeBlock {
    fn placed(&self, args: PlacedArgs<'_>) {
        // Attempt to absorb water on placement
        Self::absorb_water(args.world, args.position);
    }

    fn on_neighbor_update(&self, args: OnNeighborUpdateArgs<'_>) {
        Self::absorb_water(args.world, args.position);
    }
}

impl SpongeBlock {
    const MAX_DEPTH: u32 = 6;
    const MAX_COUNT: i32 = 64;
}

#[rocketmc_block("minecraft:wet_sponge")]
pub struct WetSpongeBlock;

impl BlockBehaviour for WetSpongeBlock {
    fn placed(&self, args: PlacedArgs<'_>) {
        {
            // Check if placed where water evaporates (EnvironmentAttributes.WATER_EVAPORATES), if so, dry out
            if args.world.dimension.water_evaporates {
                args.world.set_block_state(
                    args.position,
                    Block::SPONGE.default_state.id,
                    BlockFlags::NOTIFY_ALL,
                );

                // Play dry sound and spawn smoke particles
                args.world.play_block_sound(
                    Sound::BlockWetSpongeDries,
                    SoundCategory::Blocks,
                    *args.position,
                );

                args.world.spawn_particle(
                    Vector3::new(
                        args.position.0.x as f64 + 0.5,
                        args.position.0.y as f64 + 1.0,
                        args.position.0.z as f64 + 0.5,
                    ),
                    Vector3::new(0.25, 0.0, 0.25),
                    0.01,
                    16,
                    Particle::Cloud,
                );
            }
        }
    }
}
