use rocketmc_data::{
    Block, BlockDirection, BlockState,
    block_properties::{BeehiveProperties, HorizontalFacing},
};
use rocketmc_nbt::compound::NbtCompound;

use rocketmc_util::{
    math::position::BlockPos,
    random::{RandomGenerator, RandomImpl},
};

use crate::generation::proto_chunk::GenerationCache;

pub struct BeehiveTreeDecorator {
    pub probability: f32,
}

impl BeehiveTreeDecorator {
    pub fn generate<T: GenerationCache>(
        &self,
        chunk: &mut T,
        random: &mut RandomGenerator,
        log_positions: &[BlockPos],
        foliage_positions: &[BlockPos],
        decorations: &mut Vec<BlockPos>,
    ) {
        if log_positions.is_empty() || random.next_f32() >= self.probability {
            return;
        }

        let worldgen_facing = BlockDirection::South;
        let spawn_directions = [
            BlockDirection::East,
            BlockDirection::South,
            BlockDirection::West,
        ];

        let hive_y = foliage_positions.first().map_or_else(
            || {
                let last_log_y = log_positions.last().map_or(0, |p| p.0.y);
                (log_positions[0].0.y + 1 + random.next_bounded_i32(3)).min(last_log_y)
            },
            |first_leaf| (first_leaf.0.y - 1).max(log_positions[0].0.y + 1),
        );

        let mut hive_placements: Vec<BlockPos> = Vec::new();
        for log_pos in log_positions.iter().filter(|p| p.0.y == hive_y) {
            for dir in spawn_directions {
                hive_placements.push(log_pos.offset(dir.to_offset()));
            }
        }

        if hive_placements.is_empty() {
            return;
        }

        for i in (1..hive_placements.len()).rev() {
            let j = random.next_bounded_i32((i + 1) as i32) as usize;
            hive_placements.swap(i, j);
        }

        for pos in hive_placements {
            let in_front = pos.offset(worldgen_facing.to_offset());
            if chunk.is_air(&pos.0) && chunk.is_air(&in_front.0) {
                let mut props = BeehiveProperties::default(&Block::BEE_NEST);
                props.facing = HorizontalFacing::South;
                let state_id = props.to_state_id(&Block::BEE_NEST);
                chunk.set_block_state(&pos.0, BlockState::from_id(state_id));
                let num_bees = 2 + random.next_bounded_i32(2);
                // Vanilla `BeehiveFeature` fills the generated nest with bees,
                // each carrying a random `TicksSincePollination`.
                let mut bees = Vec::with_capacity(num_bees.max(0) as usize);
                for _ in 0..num_bees {
                    let ticks = random.next_bounded_i32(599);
                    let mut bee = NbtCompound::new();
                    bee.put_string("id", "minecraft:bee".to_string());
                    bee.put_int("TicksSincePollination", i32::try_from(ticks).unwrap_or(0));
                    let mut entry = NbtCompound::new();
                    entry.put_compound("entity_data", bee);
                    entry.put_int("ticks_in_hive", 0);
                    entry.put_int("min_ticks_in_hive", MIN_OCCUPATION_TICKS);
                    bees.push(entry.into());
                }
                let mut hive = NbtCompound::new();
                hive.put_string("id", "minecraft:beehive".to_string());
                hive.put_int("x", pos.0.x);
                hive.put_int("y", pos.0.y);
                hive.put_int("z", pos.0.z);
                hive.put_list("bees", bees);
                chunk.add_block_entity(&pos.0, hive);
                decorations.push(pos);
                break;
            }
        }
    }
}

/// Vanilla keeps a bee inside for at least two minutes before it comes back out.
const MIN_OCCUPATION_TICKS: i32 = 2400;
