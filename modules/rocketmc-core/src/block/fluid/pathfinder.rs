use super::physics;
use crate::block::fluid::flowing_trait::FlowingFluid;
use crate::world::World;
use rocketmc_data::BlockStateId;
use rocketmc_data::{
    Block, BlockDirection,
    fluid::{EnumVariants, Falling, Fluid, FluidProperties, Level},
};
use rocketmc_util::math::position::BlockPos;
use std::{collections::VecDeque, sync::Arc};

/// Represents a node in the BFS pathfinding queue for fluid flow calculation.
#[derive(Clone, Copy)]
pub struct PathNode {
    pub pos: BlockPos,
    pub distance: i32,
    pub exclude_dir: BlockDirection,
}

/// Checks if a position has a hole (downward flow opportunity) below it.
fn is_hole(world: &Arc<World>, fluid: &Fluid, pos: &BlockPos) -> bool {
    let below_pos = pos.down();
    let source_state = world.get_block_state(pos);
    let below_state = world.get_block_state(&below_pos);
    physics::is_hole(source_state, pos, below_state, &below_pos, fluid)
}

/// Determines valid spread directions for fluid flow using hole-first priority.
///
/// - Holes (downward flow opportunities) get distance 0 priority
/// - All directions with equal minimum distance are returned
/// - Returns up to 4 directions with their computed fluid states
pub fn get_spread<T: FlowingFluid + Sync + ?Sized>(
    fluid_impl: &T,
    world: &Arc<World>,
    fluid: &Fluid,
    block_pos: &BlockPos,
) -> ([(BlockDirection, BlockStateId); 4], usize) {
    let mut min_dist = 1000;
    let mut result = [(BlockDirection::North, BlockStateId::default()); 4];
    let mut result_count = 0;

    let source_state = world.get_block_state(block_pos);
    for direction in [
        BlockDirection::North,
        BlockDirection::South,
        BlockDirection::West,
        BlockDirection::East,
    ] {
        let side_pos = block_pos.offset(direction.to_offset());
        let side_state = world.get_block_state(&side_pos);
        let side_state_id = side_state.id;
        let side_block = Block::from_state_id(side_state.id);

        let side_fluid_props = fluid_impl.get_effective_props(fluid, side_state_id);

        // Vanilla canMaybePassThrough checks the washed-away tag, same-fluid
        // source state, and the merged collision face before level replacement.
        if !physics::can_maybe_pass_through(
            source_state,
            block_pos,
            side_state,
            &side_pos,
            fluid,
            direction,
        ) || !physics::can_be_replaced(side_state, side_block, fluid, Some(direction))
            || side_fluid_props
                .as_ref()
                .is_some_and(|p| p.level == Level::L8 && p.falling != Falling::True)
        {
            continue;
        }

        // Skip if no valid fluid state for this position
        let Some(new_fluid_props) = fluid_impl.get_new_liquid(world, fluid, &side_pos) else {
            continue;
        };

        let new_state_id = new_fluid_props.to_state_id(fluid);

        // Holes get distance 0
        let slope_dist = if is_hole(world, fluid, &side_pos) {
            0
        } else {
            get_in_flow_down_distance_iterative(
                fluid_impl,
                world,
                fluid,
                side_pos,
                direction.opposite(),
            )
        };

        // Clear results if we find a shorter path
        if slope_dist < min_dist {
            result_count = 0;
        }

        // Add all directions with equal minimum distance
        if slope_dist <= min_dist {
            // Check if the fluid at this position can be replaced
            let can_replace = side_fluid_props.as_ref().is_none_or(|sp| {
                // Can replace if new level is higher or if target is falling
                let target_level = i32::from(sp.level.to_index()) + 1;
                let new_level = i32::from(new_fluid_props.level.to_index()) + 1;
                new_level > target_level || sp.falling == Falling::True
            });

            if can_replace && result_count < 4 {
                result[result_count] = (direction, new_state_id);
                result_count += 1;
            }

            min_dist = slope_dist;
        }
    }
    (result, result_count)
}

/// Performs iterative BFS search to find the shortest distance to a downward flow opportunity.
///
/// Uses breadth-first search over the bounded horizontal search area. Positions are
/// marked when enqueued so the queue cannot overflow with duplicate routes.
///
/// # Returns
/// Distance to nearest hole, or 1000 if no hole found within search distance
pub fn get_in_flow_down_distance_iterative<T: FlowingFluid + Sync + ?Sized>(
    fluid_impl: &T,
    world: &Arc<World>,
    fluid: &Fluid,
    start_pos: BlockPos,
    initial_exclude_dir: BlockDirection,
) -> i32 {
    let slope_find_distance = fluid_impl.get_max_flow_distance(world);
    if slope_find_distance < 0 {
        return 1000;
    }

    let grid_size = slope_find_distance * 2 + 1;
    // The entry direction is part of the search state: vanilla's recursive
    // slope search excludes only the direction it arrived from. Reaching the
    // same column from another side must therefore remain a distinct state.
    let max_states = (grid_size * grid_size * 4) as usize;
    let mut queue = VecDeque::with_capacity(max_states);

    let get_bit_index = |pos: BlockPos, exclude_dir: BlockDirection| -> Option<usize> {
        let dx = pos.0.x - start_pos.0.x + slope_find_distance;
        let dz = pos.0.z - start_pos.0.z + slope_find_distance;
        let direction_index = match exclude_dir {
            BlockDirection::North => 0,
            BlockDirection::South => 1,
            BlockDirection::West => 2,
            BlockDirection::East => 3,
            BlockDirection::Down | BlockDirection::Up => return None,
        };
        (dx >= 0 && dx < grid_size && dz >= 0 && dz < grid_size)
            .then(|| ((dz * grid_size + dx) as usize) * 4 + direction_index)
    };

    // Mark full search states when enqueued. This avoids the old fixed 64-item
    // queue silently dropping branches, while preserving alternate arrivals
    // at the same column (which have different excluded backtracking sides).
    let mut visited_bitset = vec![0u64; max_states.div_ceil(64)];
    let Some(start_bit) = get_bit_index(start_pos, initial_exclude_dir) else {
        return 1000;
    };
    visited_bitset[start_bit / 64] |= 1u64 << (start_bit % 64);
    queue.push_back(PathNode {
        pos: start_pos,
        distance: 1,
        exclude_dir: initial_exclude_dir,
    });

    while let Some(node) = queue.pop_front() {
        // Check for a vanilla downward hole, including same-fluid blocks and
        // the merged collision face above the target block.
        if is_hole(world, fluid, &node.pos) {
            return node.distance;
        }

        if node.distance >= slope_find_distance {
            continue;
        }

        let current_state = world.get_block_state(&node.pos);
        for direction in [
            BlockDirection::North,
            BlockDirection::South,
            BlockDirection::West,
            BlockDirection::East,
        ] {
            if direction == node.exclude_dir {
                continue;
            }

            let next_pos = node.pos.offset(direction.to_offset());

            let next_state = world.get_block_state(&next_pos);
            if !physics::can_maybe_pass_through(
                current_state,
                &node.pos,
                next_state,
                &next_pos,
                fluid,
                direction,
            ) {
                continue;
            }

            let next_exclude_dir = direction.opposite();
            let Some(bit_idx) = get_bit_index(next_pos, next_exclude_dir) else {
                continue;
            };
            let word_idx = bit_idx / 64;
            let bit_pos = bit_idx % 64;
            let bit = 1u64 << bit_pos;
            if (visited_bitset[word_idx] & bit) != 0 {
                continue;
            }
            visited_bitset[word_idx] |= bit;

            queue.push_back(PathNode {
                pos: next_pos,
                distance: node.distance + 1,
                exclude_dir: next_exclude_dir,
            });
        }
    }

    1000
}
