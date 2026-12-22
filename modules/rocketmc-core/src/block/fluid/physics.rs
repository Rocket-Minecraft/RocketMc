use rocketmc_data::BlockDirection;
use rocketmc_data::BlockState;
use rocketmc_data::tag::Taggable;
use rocketmc_data::{Block, fluid::Fluid, tag};
use rocketmc_util::math::position::BlockPos;

const FACE_EPSILON: f64 = 1.0e-7;

/// Vanilla `FlowingFluid.canPassThroughWall`: the combined collision faces of
/// the source and destination must not cover the entire shared square.
/// Collision boxes are block-local, so compare the two faces in their common
/// 2D coordinate system.
#[must_use]
pub fn can_pass_through_wall(
    source_state: &BlockState,
    source_pos: &BlockPos,
    target_state: &BlockState,
    target_pos: &BlockPos,
    direction: BlockDirection,
) -> bool {
    let mut faces = Vec::new();
    faces.extend(face_rectangles(source_state, source_pos, direction, true));
    faces.extend(face_rectangles(target_state, target_pos, direction, false));
    !rectangles_cover_unit_square(&faces)
}

/// Vanilla `canMaybePassThrough`: a destination must be able to hold fluid,
/// must not already be a source of this fluid, and the shared collision face
/// must leave an opening. This server has no separate `LiquidBlockContainer`
/// abstraction, so the vanilla washed-away tag is the supported container set.
#[must_use]
pub fn can_maybe_pass_through(
    source_state: &BlockState,
    source_pos: &BlockPos,
    target_state: &BlockState,
    target_pos: &BlockPos,
    fluid: &Fluid,
    direction: BlockDirection,
) -> bool {
    let target_fluid = Fluid::from_state_id(target_state.id);
    let is_source_of_this_fluid = target_fluid.is_some_and(|target_fluid| {
        fluid.matches_type(target_fluid)
            && target_fluid.is_source(target_state.id)
            && !target_fluid.is_falling(target_state.id)
    });
    let target_block = Block::from_state_id(target_state.id);

    !is_source_of_this_fluid
        && target_block.has_tag(&tag::Block::MINECRAFT_WASHED_AWAY_BY_FLUIDS)
        && can_pass_through_wall(
            source_state,
            source_pos,
            target_state,
            target_pos,
            direction,
        )
}

/// Vanilla `FlowingFluid.isHole`: a block below is a hole when the two
/// collision shapes do not seal the shared face and the destination either
/// contains the same fluid or belongs to the washed-away-by-fluids tag.
#[must_use]
pub fn is_hole(
    source_state: &BlockState,
    source_pos: &BlockPos,
    target_state: &BlockState,
    target_pos: &BlockPos,
    fluid: &Fluid,
) -> bool {
    let target_fluid = Fluid::from_state_id(target_state.id);
    let contains_same_fluid =
        target_fluid.is_some_and(|target_fluid| fluid.matches_type(target_fluid));
    let can_hold_fluid =
        Block::from_state_id(target_state.id).has_tag(&tag::Block::MINECRAFT_WASHED_AWAY_BY_FLUIDS);

    (contains_same_fluid || can_hold_fluid)
        && can_pass_through_wall(
            source_state,
            source_pos,
            target_state,
            target_pos,
            BlockDirection::Down,
        )
}

/// Returns the collision-shape rectangles that touch the requested block face.
/// `source_face` selects the face facing `direction` on the source, or the
/// opposite face on the adjacent target.
fn face_rectangles(
    state: &BlockState,
    pos: &BlockPos,
    direction: BlockDirection,
    source_face: bool,
) -> Vec<[f64; 4]> {
    let positive_face = match direction {
        BlockDirection::East | BlockDirection::Up | BlockDirection::South => source_face,
        BlockDirection::West | BlockDirection::Down | BlockDirection::North => !source_face,
    };
    let mut rectangles = Vec::new();

    for shape in state.get_block_collision_shapes_at(pos) {
        let (normal_min, normal_max, axis_a_min, axis_a_max, axis_b_min, axis_b_max) =
            match direction {
                BlockDirection::East | BlockDirection::West => (
                    shape.min.x,
                    shape.max.x,
                    shape.min.y,
                    shape.max.y,
                    shape.min.z,
                    shape.max.z,
                ),
                BlockDirection::Up | BlockDirection::Down => (
                    shape.min.y,
                    shape.max.y,
                    shape.min.x,
                    shape.max.x,
                    shape.min.z,
                    shape.max.z,
                ),
                BlockDirection::North | BlockDirection::South => (
                    shape.min.z,
                    shape.max.z,
                    shape.min.x,
                    shape.max.x,
                    shape.min.y,
                    shape.max.y,
                ),
            };
        let touches_face = if positive_face {
            (normal_max - 1.0).abs() <= FACE_EPSILON
        } else {
            normal_min.abs() <= FACE_EPSILON
        };
        if !touches_face {
            continue;
        }

        let min_a = axis_a_min.clamp(0.0, 1.0);
        let max_a = axis_a_max.clamp(0.0, 1.0);
        let min_b = axis_b_min.clamp(0.0, 1.0);
        let max_b = axis_b_max.clamp(0.0, 1.0);
        if max_a - min_a > FACE_EPSILON && max_b - min_b > FACE_EPSILON {
            rectangles.push([min_a, min_b, max_a, max_b]);
        }
    }

    rectangles
}

/// Tests whether a union of axis-aligned rectangles covers the full unit face.
fn rectangles_cover_unit_square(rectangles: &[[f64; 4]]) -> bool {
    if rectangles.is_empty() {
        return false;
    }

    let mut xs = vec![0.0, 1.0];
    let mut ys = vec![0.0, 1.0];
    for rect in rectangles {
        xs.extend([rect[0], rect[2]]);
        ys.extend([rect[1], rect[3]]);
    }
    xs.sort_by(f64::total_cmp);
    ys.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() <= FACE_EPSILON);
    ys.dedup_by(|a, b| (*a - *b).abs() <= FACE_EPSILON);

    for x_pair in xs.windows(2) {
        if x_pair[1] - x_pair[0] <= FACE_EPSILON {
            continue;
        }
        let x = f64::midpoint(x_pair[0], x_pair[1]);
        for y_pair in ys.windows(2) {
            if y_pair[1] - y_pair[0] <= FACE_EPSILON {
                continue;
            }
            let y = f64::midpoint(y_pair[0], y_pair[1]);
            if !rectangles.iter().any(|rect| {
                x >= rect[0] - FACE_EPSILON
                    && x <= rect[2] + FACE_EPSILON
                    && y >= rect[1] - FACE_EPSILON
                    && y <= rect[3] + FACE_EPSILON
            }) {
                return false;
            }
        }
    }

    true
}

/// Check if a specific block can be replaced by fluid (based on block properties)
///
/// `direction` is the direction the fluid would spread into the position.
/// `None` is retained for callers that only need ordinary block replacement;
/// slope traversal uses [`can_maybe_pass_through`] so it can also check tags
/// and the merged collision face.
#[must_use]
pub fn can_be_replaced(
    block_state: &BlockState,
    block: &Block,
    fluid: &Fluid,
    direction: Option<BlockDirection>,
) -> bool {
    // Waterlogged blocks should not be replaced by water
    if block.is_waterlogged(block_state.id) {
        return false;
    }

    // Fluid Logic
    //
    // `Fluid::from_state_id` maps air states to `Fluid::EMPTY`, which is not
    // a real fluid and must not enter the cross-fluid replacement rules.
    // Vanilla `FlowingFluid.canHoldAnyFluid` also accepts blocks in
    // `minecraft:washed_away_by_fluids` (including all air variants), so that
    // tag must be checked in the block-replacement path below.
    let other_fluid = Fluid::from_state_id(block_state.id).filter(|f| f.id != Fluid::EMPTY.id);
    if let Some(other_fluid) = other_fluid {
        if !fluid.matches_type(other_fluid) {
            return match direction {
                // Traversal (vanilla `canMaybePassThrough`): another fluid
                // block is not a washed-away block or a liquid container, so
                // it is not a valid slope-search path or downward hole.
                None => false,
                // Vanilla `WaterFluid.canBeReplacedWith`: water is only
                // replaced by other fluids flowing into it from above.
                Some(_) if other_fluid.has_tag(&tag::Fluid::MINECRAFT_WATER) => {
                    direction == Some(BlockDirection::Down)
                }
                // Vanilla `LavaFluid.canBeReplacedWith`: lava is only
                // replaced by water, and only when it is tall enough
                // (`height >= 0.44444445`: sources and flowing lava with
                // amount >= 4). Shallow flowing lava is not entered; the
                // water flows around it instead, and the lava is instead
                // converted to cobblestone by its neighbour update.
                Some(_) => {
                    fluid.has_tag(&tag::Fluid::MINECRAFT_WATER)
                        && other_fluid.get_height(block_state.id) >= 0.44444445f32
                }
            };
        }
        // Replace current fluid if it is a falling source
        if other_fluid.is_source(block_state.id) && other_fluid.is_falling(block_state.id) {
            return true;
        }
        return false;
    }

    let id = block.id;

    // Blocks that fluid should never replace. Everything vanilla washes away
    // lives in `#minecraft:washed_away_by_fluids` (checked below), so this
    // list must not contradict it: kelp, seagrass, the dripleaves, scaffolding,
    // wall corals and the straw bed are all in the vanilla tag and therefore
    // replaceable (the straw bed is not part of `#minecraft:beds`). The
    // remaining entries are not in the tag but have a
    // `PistonBehavior::Destroy`, so they need the explicit exclusion.
    if block.has_tag(&tag::Block::MINECRAFT_DOORS)
        || block.has_tag(&tag::Block::MINECRAFT_BEDS)
        || block.has_tag(&tag::Block::MINECRAFT_LEAVES)
        || block.has_tag(&tag::Block::MINECRAFT_PRESSURE_PLATES)
        || block.has_tag(&tag::Block::C_CLUSTERS)
        || block.has_tag(&tag::Block::MINECRAFT_SHULKER_BOXES)
        || block.has_tag(&tag::Block::MINECRAFT_PORTALS)
        || id == Block::BELL.id
        || id == Block::CAKE.id
        || id == Block::CONDUIT.id
        || id == Block::CAMPFIRE.id
        || id == Block::DRAGON_EGG.id
        || id == Block::LADDER.id
        || id == Block::POINTED_DRIPSTONE.id
    {
        return false;
    }

    // Only replace air, explicitly replaceable blocks, or carpets
    block_state.replaceable()
        || block_state.is_air()
        || block.has_tag(&tag::Block::MINECRAFT_WASHED_AWAY_BY_FLUIDS)
        || block.has_tag(&tag::Block::MINECRAFT_WOOL_CARPETS)
        // Only use PistonBehavior::Destroy if it didn't pass the checks above
        || block_state.piston_behavior == rocketmc_data::block_state::PistonBehavior::Destroy
}

#[cfg(test)]
mod tests {
    use super::{can_maybe_pass_through, can_pass_through_wall};
    use rocketmc_data::{Block, BlockDirection, fluid::Fluid};
    use rocketmc_util::math::position::BlockPos;

    #[test]
    fn empty_collision_faces_allow_fluid_to_pass() {
        let source_pos = BlockPos::new(0, 64, 0);
        let target_pos = BlockPos::new(1, 64, 0);
        assert!(can_pass_through_wall(
            Block::AIR.default_state,
            &source_pos,
            Block::AIR.default_state,
            &target_pos,
            BlockDirection::East,
        ));
    }

    #[test]
    fn full_cube_collision_face_blocks_fluid() {
        let source_pos = BlockPos::new(0, 64, 0);
        let target_pos = BlockPos::new(1, 64, 0);
        assert!(!can_pass_through_wall(
            Block::AIR.default_state,
            &source_pos,
            Block::STONE.default_state,
            &target_pos,
            BlockDirection::East,
        ));
    }

    #[test]
    fn air_is_a_valid_fluid_path_but_a_same_fluid_source_is_not() {
        let source_pos = BlockPos::new(0, 64, 0);
        let target_pos = BlockPos::new(1, 64, 0);
        assert!(can_maybe_pass_through(
            Block::WATER.default_state,
            &source_pos,
            Block::AIR.default_state,
            &target_pos,
            &Fluid::WATER,
            BlockDirection::East,
        ));
        assert!(!can_maybe_pass_through(
            Block::WATER.default_state,
            &source_pos,
            Block::WATER.default_state,
            &target_pos,
            &Fluid::WATER,
            BlockDirection::East,
        ));
    }
}
