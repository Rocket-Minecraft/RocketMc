use rocketmc_data::fluid::Fluid;
use rocketmc_data::tag::Taggable;
use rocketmc_data::{Block, BlockDirection, BlockState};
use rocketmc_util::math::{boundingbox::BoundingBox, position::BlockPos, vector3::Vector3};

use crate::world::BlockAccessor;

/// Block shape selection mode for [`ClipContext`], matching vanilla `ClipContext.Block`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipBlock {
    /// Tests physical collision shapes (`BlockState::collision_shapes`).
    Collider,
    /// Tests outline selection shapes (`BlockState::outline_shapes`).
    Outline,
    /// Tests visual occlusion shapes (`BlockState::visual_shapes`) for line-of-sight.
    Visual,
    /// Tests full block shape for blocks in `#minecraft:fall_damage_resetting`.
    FallDamageResetting,
}

/// Fluid selection mode for [`ClipContext`], matching vanilla `ClipContext.Fluid`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipFluid {
    /// Ignores all fluids.
    None,
    /// Hits source fluid blocks and waterlogged blocks.
    SourceOnly,
    /// Hits any non-empty fluid.
    Any,
    /// Hits water (source or flowing) and waterlogged blocks.
    Water,
}

/// Context for raycasting / line segment clipping against the world, matching vanilla `ClipContext`.
#[derive(Clone, Debug)]
pub struct ClipContext {
    pub from: Vector3<f64>,
    pub to: Vector3<f64>,
    pub block: ClipBlock,
    pub fluid: ClipFluid,
}

impl ClipContext {
    #[must_use]
    pub const fn new(
        from: Vector3<f64>,
        to: Vector3<f64>,
        block: ClipBlock,
        fluid: ClipFluid,
    ) -> Self {
        Self {
            from,
            to,
            block,
            fluid,
        }
    }
}

/// Result of clipping a ray against blocks and fluids in the world, matching vanilla `BlockHitResult`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockHitResult {
    /// The exact world coordinate of the hit, or the end position if the ray missed.
    pub location: Vector3<f64>,
    /// The block face that was hit, or the nearest face to the incoming ray if missed.
    pub direction: BlockDirection,
    /// The coordinates of the block that was hit, or the block containing the end position if missed.
    pub block_pos: BlockPos,
    /// True if no block or fluid was hit along the ray.
    pub is_miss: bool,
    /// True if the ray began inside the shape.
    pub is_inside: bool,
}

impl BlockHitResult {
    #[must_use]
    pub const fn hit(
        location: Vector3<f64>,
        direction: BlockDirection,
        block_pos: BlockPos,
        is_inside: bool,
    ) -> Self {
        Self {
            location,
            direction,
            block_pos,
            is_miss: false,
            is_inside,
        }
    }

    #[must_use]
    pub const fn miss(
        location: Vector3<f64>,
        direction: BlockDirection,
        block_pos: BlockPos,
    ) -> Self {
        Self {
            location,
            direction,
            block_pos,
            is_miss: true,
            is_inside: false,
        }
    }

    #[inline]
    #[must_use]
    pub const fn is_miss(&self) -> bool {
        self.is_miss
    }

    #[inline]
    #[must_use]
    pub const fn is_hit(&self) -> bool {
        !self.is_miss
    }

    /// Returns the cursor position within the block `[0.0, 1.0]`, matching vanilla.
    #[must_use]
    pub fn cursor_pos(&self) -> Vector3<f32> {
        Vector3::new(
            (self.location.x - f64::from(self.block_pos.0.x)) as f32,
            (self.location.y - f64::from(self.block_pos.0.y)) as f32,
            (self.location.z - f64::from(self.block_pos.0.z)) as f32,
        )
    }

    /// Vanilla `withDirection`: returns a copy of this result with an overridden face direction.
    #[must_use]
    pub const fn with_direction(mut self, direction: BlockDirection) -> Self {
        self.direction = direction;
        self
    }
}

/// Vanilla `AABB.clipPoint`: accepts the entry face for one axis only when the
/// segment crosses it strictly inside `(0, 1)` and the crossing point is within
/// the other two axes (tolerance `1.0E-7`). Keeps `direction` when it does not.
#[expect(clippy::too_many_arguments)]
fn clip_point(
    scale: &mut f64,
    direction: Option<BlockDirection>,
    da: f64,
    db: f64,
    dc: f64,
    point: f64,
    min_b: f64,
    max_b: f64,
    min_c: f64,
    max_c: f64,
    new_direction: BlockDirection,
    from_a: f64,
    from_b: f64,
    from_c: f64,
) -> Option<BlockDirection> {
    let s = (point - from_a) / da;
    let pb = from_b + s * db;
    let pc = from_c + s * dc;
    if 0.0 < s
        && s < *scale
        && min_b - 1.0e-7 < pb
        && pb < max_b + 1.0e-7
        && min_c - 1.0e-7 < pc
        && pc < max_c + 1.0e-7
    {
        *scale = s;
        Some(new_direction)
    } else {
        direction
    }
}

/// Intersects a ray segment from `from` to `to` with an AABB defined by `min` and `max`,
/// matching vanilla `AABB.clip`/`getDirection`/`clipPoint`.
///
/// Returns `Some((t, hit_direction, hit_pos, is_inside))` where `t` is in `(0.0, 1.0)`,
/// or `None` if the ray does not enter the box.
///
/// A segment only hits when it strictly crosses one of the box's entry faces
/// (`0.0 < s < 1.0`, in vanilla `AABB.clipPoint`); a ray that starts inside the
/// box, or merely grazes a face at its start or end point, is a miss. The old
/// slab-based test accepted those grazing touches, and because an explosion
/// centre rests exactly on the surface of the block below it, nearly every
/// `getSeenPercent` sample ray of a standing victim ended exactly on that
/// boundary — so explosions (creepers especially) dealt their `+ 1.0` minimum
/// damage instead of the exposure-scaled amount.
#[must_use]
pub fn intersects_aabb_with_hit(
    from: Vector3<f64>,
    to: Vector3<f64>,
    min: Vector3<f64>,
    max: Vector3<f64>,
) -> Option<(f64, BlockDirection, Vector3<f64>, bool)> {
    let dir = to.sub(&from);
    // Vanilla `scaleReference`: the smallest crossing distance accepted so far.
    let mut scale = 1.0;
    let mut direction = None;

    if dir.x > 1.0e-7 {
        direction = clip_point(
            &mut scale,
            direction,
            dir.x,
            dir.y,
            dir.z,
            min.x,
            min.y,
            max.y,
            min.z,
            max.z,
            BlockDirection::West,
            from.x,
            from.y,
            from.z,
        );
    } else if dir.x < -1.0e-7 {
        direction = clip_point(
            &mut scale,
            direction,
            dir.x,
            dir.y,
            dir.z,
            max.x,
            min.y,
            max.y,
            min.z,
            max.z,
            BlockDirection::East,
            from.x,
            from.y,
            from.z,
        );
    }

    if dir.y > 1.0e-7 {
        direction = clip_point(
            &mut scale,
            direction,
            dir.y,
            dir.z,
            dir.x,
            min.y,
            min.z,
            max.z,
            min.x,
            max.x,
            BlockDirection::Down,
            from.y,
            from.z,
            from.x,
        );
    } else if dir.y < -1.0e-7 {
        direction = clip_point(
            &mut scale,
            direction,
            dir.y,
            dir.z,
            dir.x,
            max.y,
            min.z,
            max.z,
            min.x,
            max.x,
            BlockDirection::Up,
            from.y,
            from.z,
            from.x,
        );
    }

    if dir.z > 1.0e-7 {
        direction = clip_point(
            &mut scale,
            direction,
            dir.z,
            dir.x,
            dir.y,
            min.z,
            min.x,
            max.x,
            min.y,
            max.y,
            BlockDirection::North,
            from.z,
            from.x,
            from.y,
        );
    } else if dir.z < -1.0e-7 {
        direction = clip_point(
            &mut scale,
            direction,
            dir.z,
            dir.x,
            dir.y,
            max.z,
            min.x,
            max.x,
            min.y,
            max.y,
            BlockDirection::South,
            from.z,
            from.x,
            from.y,
        );
    }

    // Vanilla `AABB.clip(Iterable, ...)` reports `isInside = false` for a
    // block clip; a strict face crossing is never an inside hit.
    let direction = direction?;
    let hit_pos = from + dir * scale;
    Some((scale, direction, hit_pos, false))
}

fn clip_block_shapes(
    shapes: impl Iterator<Item = BoundingBox>,
    _state: &BlockState,
    block_pos: &BlockPos,
    from: Vector3<f64>,
    to: Vector3<f64>,
) -> Option<(f64, BlockDirection, Vector3<f64>, bool)> {
    let mut closest_hit: Option<(f64, BlockDirection, Vector3<f64>, bool)> = None;

    for shape in shapes {
        let world_min = shape.min.add(&block_pos.0.to_f64());
        let world_max = shape.max.add(&block_pos.0.to_f64());

        if let Some((t, dir, hit_pos, is_inside)) =
            intersects_aabb_with_hit(from, to, world_min, world_max)
            && closest_hit
                .as_ref()
                .is_none_or(|(closest_t, _, _, _)| t < *closest_t)
        {
            closest_hit = Some((t, dir, hit_pos, is_inside));
        }
    }

    closest_hit
}

fn clip_fluid(
    state: &BlockState,
    block_pos: &BlockPos,
    from: Vector3<f64>,
    to: Vector3<f64>,
    fluid_mode: ClipFluid,
) -> Option<(f64, BlockDirection, Vector3<f64>, bool)> {
    let should_clip = match fluid_mode {
        ClipFluid::None => false,
        ClipFluid::SourceOnly => {
            state.is_waterlogged()
                || Fluid::from_state_id(state.id)
                    .is_some_and(|f| f.id == Fluid::WATER.id || f.id == Fluid::LAVA.id)
        }
        ClipFluid::Any => {
            state.is_waterlogged()
                || Fluid::from_state_id(state.id).is_some_and(|f| f != &Fluid::EMPTY)
        }
        ClipFluid::Water => {
            state.is_waterlogged()
                || Fluid::from_state_id(state.id)
                    .is_some_and(|f| f.id == Fluid::WATER.id || f.id == Fluid::FLOWING_WATER.id)
        }
    };

    if !should_clip {
        return None;
    }

    let world_min = block_pos.0.to_f64();
    let world_max = world_min.add_raw(1.0, 1.0, 1.0);
    intersects_aabb_with_hit(from, to, world_min, world_max)
}

fn check_block(
    accessor: &(impl BlockAccessor + ?Sized),
    block_pos: &BlockPos,
    from: Vector3<f64>,
    to: Vector3<f64>,
    context: &ClipContext,
) -> Option<BlockHitResult> {
    let state = accessor.get_block_state(block_pos);

    let block_hit = match context.block {
        ClipBlock::Collider | ClipBlock::Visual => clip_block_shapes(
            state.get_block_collision_shapes_at(block_pos),
            state,
            block_pos,
            from,
            to,
        ),
        ClipBlock::Outline => clip_block_shapes(
            state.get_block_outline_shapes_at(block_pos),
            state,
            block_pos,
            from,
            to,
        ),
        ClipBlock::FallDamageResetting => {
            if Block::from_state_id(state.id)
                .has_tag(&rocketmc_data::tag::Block::MINECRAFT_FALL_DAMAGE_RESETTING)
            {
                let world_min = block_pos.0.to_f64();
                let world_max = world_min.add_raw(1.0, 1.0, 1.0);
                intersects_aabb_with_hit(from, to, world_min, world_max)
            } else {
                None
            }
        }
    };

    let fluid_hit = clip_fluid(state, block_pos, from, to, context.fluid);

    match (block_hit, fluid_hit) {
        (Some((bt, bdir, bpos, binside)), Some((ft, fdir, fpos, finside))) => {
            if bt <= ft {
                Some(BlockHitResult::hit(bpos, bdir, *block_pos, binside))
            } else {
                Some(BlockHitResult::hit(fpos, fdir, *block_pos, finside))
            }
        }
        (Some((_, bdir, bpos, binside)), None) => {
            Some(BlockHitResult::hit(bpos, bdir, *block_pos, binside))
        }
        (None, Some((_, fdir, fpos, finside))) => {
            Some(BlockHitResult::hit(fpos, fdir, *block_pos, finside))
        }
        (None, None) => None,
    }
}

/// Traces a ray segment through the block grid from `context.from` to `context.to`,
/// testing voxel shapes and fluid shapes according to `context`.
/// Matches vanilla `BlockGetter.clip(ClipContext)`.
pub fn clip(accessor: &(impl BlockAccessor + ?Sized), context: &ClipContext) -> BlockHitResult {
    let from = context.from;
    let to = context.to;
    traverse_blocks(from, to, |block| {
        check_block(accessor, block, from, to, context)
    })
    .unwrap_or_else(|| {
        let miss_vec = from.sub(&to);
        let miss_dir = if from == to {
            BlockDirection::Up
        } else {
            BlockDirection::get_nearest(miss_vec.x, miss_vec.y, miss_vec.z)
        };
        BlockHitResult::miss(to, miss_dir, BlockPos::floored_v(to))
    })
}

pub fn traverse_blocks<T>(
    from: Vector3<f64>,
    to: Vector3<f64>,
    mut visit: impl FnMut(&BlockPos) -> Option<T>,
) -> Option<T> {
    if from == to {
        return None;
    }

    let adjust = -1.0e-7f64;
    let d_to = to.lerp(&from, adjust);
    let d_from = from.lerp(&to, adjust);

    let mut block = BlockPos::floored(d_from.x, d_from.y, d_from.z);

    if let Some(hit) = visit(&block) {
        return Some(hit);
    }

    let difference = d_to.sub(&d_from);
    let step = difference.sign();

    let delta = Vector3::new(
        if step.x == 0 {
            f64::MAX
        } else {
            f64::from(step.x) / difference.x
        },
        if step.y == 0 {
            f64::MAX
        } else {
            f64::from(step.y) / difference.y
        },
        if step.z == 0 {
            f64::MAX
        } else {
            f64::from(step.z) / difference.z
        },
    );

    let mut next = Vector3::new(
        delta.x
            * if step.x > 0 {
                1.0 - (d_from.x - d_from.x.floor())
            } else {
                d_from.x - d_from.x.floor()
            },
        delta.y
            * if step.y > 0 {
                1.0 - (d_from.y - d_from.y.floor())
            } else {
                d_from.y - d_from.y.floor()
            },
        delta.z
            * if step.z > 0 {
                1.0 - (d_from.z - d_from.z.floor())
            } else {
                d_from.z - d_from.z.floor()
            },
    );

    while next.x <= 1.0 || next.y <= 1.0 || next.z <= 1.0 {
        if next.x < next.y {
            if next.x < next.z {
                block.0.x += step.x;
                next.x += delta.x;
            } else {
                block.0.z += step.z;
                next.z += delta.z;
            }
        } else if next.y < next.z {
            block.0.y += step.y;
            next.y += delta.y;
        } else {
            block.0.z += step.z;
            next.z += delta.z;
        }

        if let Some(hit) = visit(&block) {
            return Some(hit);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use rocketmc_data::BlockStateId;
    use rustc_hash::FxHashMap;

    struct TestWorld {
        blocks: FxHashMap<BlockPos, BlockStateId>,
    }

    impl TestWorld {
        fn new() -> Self {
            Self {
                blocks: FxHashMap::default(),
            }
        }

        fn set_block(&mut self, pos: BlockPos, block: &'static Block) {
            self.blocks.insert(pos, block.default_state.id);
        }
    }

    impl BlockAccessor for TestWorld {
        fn get_block(&self, position: &BlockPos) -> &'static Block {
            let state_id = self.get_block_state_id(position);
            Block::from_state_id(state_id)
        }

        fn get_block_state(&self, position: &BlockPos) -> &'static BlockState {
            self.get_block_state_id(position).to_state()
        }

        fn get_block_state_id(&self, position: &BlockPos) -> BlockStateId {
            self.blocks
                .get(position)
                .copied()
                .unwrap_or(Block::AIR.default_state.id)
        }

        fn get_block_and_state(
            &self,
            position: &BlockPos,
        ) -> (&'static Block, &'static BlockState) {
            let state_id = self.get_block_state_id(position);
            BlockState::from_id_with_block(state_id)
        }
    }

    #[test]
    fn ray_miss_in_air() {
        let world = TestWorld::new();
        let context = ClipContext::new(
            Vector3::new(0.5, 0.5, 0.5),
            Vector3::new(5.5, 0.5, 0.5),
            ClipBlock::Outline,
            ClipFluid::None,
        );
        let hit = world.clip(&context);
        assert!(hit.is_miss());
        assert!(!hit.is_hit());
        assert_eq!(hit.block_pos, BlockPos::new(5, 0, 0));
    }

    #[test]
    fn ray_hits_solid_block() {
        let mut world = TestWorld::new();
        world.set_block(BlockPos::new(3, 0, 0), &Block::STONE);

        let context = ClipContext::new(
            Vector3::new(0.5, 0.5, 0.5),
            Vector3::new(5.5, 0.5, 0.5),
            ClipBlock::Outline,
            ClipFluid::None,
        );
        let hit = world.clip(&context);
        assert!(hit.is_hit());
        assert!(!hit.is_miss());
        assert_eq!(hit.block_pos, BlockPos::new(3, 0, 0));
        assert_eq!(hit.direction, BlockDirection::West);
        assert!((hit.location.x - 3.0).abs() < 1e-5);
        assert!((hit.location.y - 0.5).abs() < 1e-5);
        assert!((hit.location.z - 0.5).abs() < 1e-5);
        assert!(!hit.is_inside);
    }

    #[test]
    fn ray_fluid_handling() {
        let mut world = TestWorld::new();
        world.set_block(BlockPos::new(3, 0, 0), &Block::WATER);

        // Fluid NONE should pass right through water
        let hit_none = world.clip(&ClipContext::new(
            Vector3::new(0.5, 0.5, 0.5),
            Vector3::new(5.5, 0.5, 0.5),
            ClipBlock::Outline,
            ClipFluid::None,
        ));
        assert!(hit_none.is_miss());

        // Fluid SOURCE_ONLY should hit water
        let hit_source = world.clip(&ClipContext::new(
            Vector3::new(0.5, 0.5, 0.5),
            Vector3::new(5.5, 0.5, 0.5),
            ClipBlock::Outline,
            ClipFluid::SourceOnly,
        ));
        assert!(hit_source.is_hit());
        assert_eq!(hit_source.block_pos, BlockPos::new(3, 0, 0));
        assert_eq!(hit_source.direction, BlockDirection::West);

        // Fluid ANY should hit water
        let hit_any = world.clip(&ClipContext::new(
            Vector3::new(0.5, 0.5, 0.5),
            Vector3::new(5.5, 0.5, 0.5),
            ClipBlock::Collider,
            ClipFluid::Any,
        ));
        assert!(hit_any.is_hit());
        assert_eq!(hit_any.block_pos, BlockPos::new(3, 0, 0));
    }

    #[test]
    fn ray_inside_block_misses_like_vanilla() {
        let mut world = TestWorld::new();
        world.set_block(BlockPos::new(0, 0, 0), &Block::STONE);

        // Vanilla `AABB.clipPoint` only accepts a strictly crossed entry face
        // (`0.0 < s < 1.0`), so a ray starting inside a collider passes
        // through it: the escape through the top face is not an entry.
        let hit = world.clip(&ClipContext::new(
            Vector3::new(0.5, 0.5, 0.5),
            Vector3::new(0.5, 2.5, 0.5),
            ClipBlock::Collider,
            ClipFluid::None,
        ));
        assert!(hit.is_miss());
    }

    #[test]
    fn ray_touching_box_end_is_a_miss_like_vanilla() {
        // Regression test for the exposure bug: an explosion centre rests
        // exactly on the surface of the block below it, so the victim's sample
        // rays end exactly on that collider boundary. The old slab test
        // accepted the grazing touch (t == 1.0) and blocked the ray; vanilla
        // `clipPoint` needs `s < 1.0` strictly and sees through it.
        let mut world = TestWorld::new();
        world.set_block(BlockPos::new(3, 0, 0), &Block::STONE);

        let hit = world.clip(&ClipContext::new(
            Vector3::new(0.5, 1.5, 0.5),
            Vector3::new(3.5, 1.0, 0.5), // ends exactly on the stone's top face
            ClipBlock::Collider,
            ClipFluid::None,
        ));
        assert!(hit.is_miss());
    }

    #[test]
    fn ray_crossing_box_face_hits_like_vanilla() {
        let mut world = TestWorld::new();
        world.set_block(BlockPos::new(3, 0, 0), &Block::STONE);

        let hit = world.clip(&ClipContext::new(
            Vector3::new(3.5, 1.5, 0.5),
            Vector3::new(3.5, 0.5, 0.5), // enters the stone through its top face
            ClipBlock::Collider,
            ClipFluid::None,
        ));
        assert!(hit.is_hit());
        assert_eq!(hit.block_pos, BlockPos::new(3, 0, 0));
        assert_eq!(hit.direction, BlockDirection::Up);
        assert!(!hit.is_inside);
        assert!((hit.location.y - 1.0).abs() < 1e-5);
    }

    #[test]
    fn visual_shapes_line_of_sight() {
        let mut world = TestWorld::new();
        let from = Vector3::new(0.5, 0.5, 0.5);
        let to = Vector3::new(5.5, 0.5, 0.5);

        // Clear line of sight in air
        let hit_air = world.clip(&ClipContext::new(
            from,
            to,
            ClipBlock::Visual,
            ClipFluid::None,
        ));
        assert!(hit_air.is_miss());

        // Blocked line of sight with stone
        world.set_block(BlockPos::new(2, 0, 0), &Block::STONE);
        let hit_stone = world.clip(&ClipContext::new(
            from,
            to,
            ClipBlock::Visual,
            ClipFluid::None,
        ));
        assert!(hit_stone.is_hit());
        assert_eq!(hit_stone.block_pos, BlockPos::new(2, 0, 0));
    }
}
