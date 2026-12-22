use std::sync::Arc;

use crate::{
    block::{
        BlockBehaviour, BrokenArgs, CanPlaceAtArgs, GetStateForNeighborUpdateArgs,
        OnLandedUponArgs, OnPlaceArgs, PathComputationType, PlacedArgs, RandomTickArgs,
    },
    entity::player::Player,
    world::World,
};
use rand::RngExt;
use rocketmc_data::{
    Block, BlockDirection, BlockState, BlockStateId,
    block_properties::{PointedDripstoneLikeProperties, SpeleothemThickness, VerticalDirection},
    fluid::Fluid,
    tag::Taggable,
    world::WorldEvent,
};
use rocketmc_macros::rocketmc_block_from_tag;
use rocketmc_util::math::{boundingbox::BoundingBox, position::BlockPos};
use rocketmc_world::{
    tick::TickPriority,
    world::{BlockAccessor, BlockFlags},
};

#[rocketmc_block_from_tag("minecraft:speleothems")]
pub struct DripstoneBlock;

impl BlockBehaviour for DripstoneBlock {
    fn can_place_at(&self, args: CanPlaceAtArgs<'_>) -> bool {
        can_place_at_pos(
            args.block_accessor,
            args.block,
            args.position,
            args.direction,
            args.player,
        )
    }

    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut dripstone_props = PointedDripstoneLikeProperties::default(args.block);
        dripstone_props.waterlogged = args.replacing.water_source();
        let Some(support_block_ver_dir) = get_support_block_vertical_direction(
            args.world,
            args.block,
            args.position,
            Some(args.direction),
            Some(args.player),
        ) else {
            return Block::AIR.default_state.id;
        };

        dripstone_props.vertical_direction = flip_dir(support_block_ver_dir);
        dripstone_props.to_state_id(args.block)
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        let (len, vertical_dir) = get_stalagmite_or_stalactite_len_and_dir_from_tip_pos(
            args.world,
            args.block,
            args.position,
            args.state_id,
        );
        match vertical_dir {
            VerticalDirection::Up => {
                update_stalagmite(args.world, args.block, len, args.position);
            }
            VerticalDirection::Down => {
                update_stalactite(args.world, args.block, len, args.position);
            }
        }
    }

    fn broken(&self, args: BrokenArgs<'_>) {
        let broken_dripstone_props = PointedDripstoneLikeProperties::from_state_id(args.state.id);
        let new_tip_pos = match broken_dripstone_props.vertical_direction {
            VerticalDirection::Up => args.position.down(),
            VerticalDirection::Down => args.position.up(),
        };

        let (len, vertical_dir) = get_stalagmite_or_stalactite_len_and_dir_from_tip_pos(
            args.world,
            args.block,
            &new_tip_pos,
            args.state.id,
        );
        match vertical_dir {
            VerticalDirection::Up => {
                update_stalagmite(args.world, args.block, len, &new_tip_pos);
            }
            VerticalDirection::Down => {
                update_stalactite(args.world, args.block, len, &new_tip_pos);
            }
        }
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        let mut dripstone_props = PointedDripstoneLikeProperties::from_state_id(args.state_id);
        if dripstone_props.waterlogged {
            args.world.schedule_fluid_tick(
                &Fluid::WATER,
                *args.position,
                Fluid::WATER.flow_speed as u16,
                TickPriority::Normal,
            );
        }
        if !can_place_at_pos(args.world, args.block, args.position, None, None) {
            return Block::AIR.default_state.id;
        }
        if dripstone_props.thickness != SpeleothemThickness::TipMerge {
            return args.state_id;
        }
        match dripstone_props.vertical_direction {
            VerticalDirection::Up => {
                let block_above = args.world.get_block(&args.position.up());
                if block_above != args.block {
                    dripstone_props.thickness = SpeleothemThickness::Tip;
                    return dripstone_props.to_state_id(args.block);
                }
            }
            VerticalDirection::Down => {
                let block_below = args.world.get_block(&args.position.down());
                if block_below != args.block {
                    dripstone_props.thickness = SpeleothemThickness::Tip;
                    return dripstone_props.to_state_id(args.block);
                }
            }
        }
        args.state_id
    }

    fn on_landed_upon(&self, args: OnLandedUponArgs<'_>) {
        let entity_pos = args.entity.get_entity().pos.load();
        let pos = BlockPos::floored(entity_pos.x, entity_pos.y, entity_pos.z);
        let (block, state_id) = args.world.get_block_and_state_id(&pos);
        if block == &Block::POINTED_DRIPSTONE {
            let props = PointedDripstoneLikeProperties::from_state_id(state_id);
            if props.vertical_direction == VerticalDirection::Up
                && props.thickness == SpeleothemThickness::Tip
            {
                if let Some(living) = args.entity.get_living_entity() {
                    living.handle_fall_damage(args.entity, args.fall_distance + 2.5, 2.0);
                }
                return;
            }
        }
        if let Some(living) = args.entity.get_living_entity() {
            living.handle_fall_damage(args.entity, args.fall_distance, 1.0);
        }
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }

    fn random_tick(&self, args: RandomTickArgs<'_>) {
        // Vanilla `PointedDripstoneBlock.randomTick` (fluid transfer) runs
        // before `SpeleothemBlock.randomTick` (growth). Both only consider the
        // uppermost block of a hanging column (`isStalactiteStartPos`).
        let state_id = args.world.get_block_state_id(args.position);
        let props = PointedDripstoneLikeProperties::from_state_id(state_id);
        if props.vertical_direction != VerticalDirection::Down
            || args.world.get_block(&args.position.up()) == args.block
        {
            return;
        }

        if args.block == &Block::POINTED_DRIPSTONE {
            Self::maybe_transfer_fluid(
                args.world,
                args.block,
                args.position,
                &props,
                rand::rng().random::<f32>(),
            );
        }

        if rand::rng().random::<f32>() < GROWTH_CHANCE_PER_RANDOM_TICK {
            self.grow_stalactite_or_stalagmite_if_possible(
                args.world,
                args.block,
                args.position,
                &props,
            );
        }
    }
}

/// The fluid a stalactite can drip, vanilla `PointedDripstoneBlock.FluidInfo`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DripFluid {
    Water,
    Lava,
}

/// Vanilla `PointedDripstoneBlock` constants.
const MAX_SEARCH_LENGTH_WHEN_CHECKING_DRIP_TYPE: u32 = 11;
const MAX_SEARCH_LENGTH_BETWEEN_STALACTITE_TIP_AND_CAULDRON: u32 = 11;
const WATER_TRANSFER_PROBABILITY_PER_RANDOM_TICK: f32 = 0.175_781_25;
const LAVA_TRANSFER_PROBABILITY_PER_RANDOM_TICK: f32 = 0.058_593_75;
/// Vanilla `SpeleothemBlock.randomTick` growth chance.
const GROWTH_CHANCE_PER_RANDOM_TICK: f32 = 0.011_377_778;
/// Vanilla `SpeleothemBlock.getMaxGrowthLength` for pointed dripstone.
const MAX_GROWTH_LENGTH: u32 = 7;
/// Vanilla `SpeleothemBlock.growStalagmiteBelow` scan length.
const STALAGMITE_SCAN_LENGTH: u32 = 10;

impl DripstoneBlock {
    /// Vanilla `PointedDripstoneBlock.maybeTransferFluid`: the randomly ticked
    /// `start` block is the top of a hanging column; a water source two blocks
    /// above the chain (mud counts as water unless it evaporates in this
    /// dimension) drips into a fillable cauldron below the tip or turns the
    /// mud into clay.
    fn maybe_transfer_fluid(
        world: &Arc<World>,
        speleothem: &Block,
        start: &BlockPos,
        start_props: &PointedDripstoneLikeProperties,
        random_value: f32,
    ) {
        // Decompiled vanilla: `!(rv > 0.17578125) || !(rv > 0.05859375)`,
        // i.e. `rv <= 0.17578125`; the lava probability is re-checked below.
        if random_value > WATER_TRANSFER_PROBABILITY_PER_RANDOM_TICK {
            return;
        }

        let Some((source_pos, fluid, source_block)) =
            get_fluid_above_stalactite(world, speleothem, start, start_props)
        else {
            return;
        };
        let transfer_probability = match fluid {
            DripFluid::Water => WATER_TRANSFER_PROBABILITY_PER_RANDOM_TICK,
            DripFluid::Lava => LAVA_TRANSFER_PROBABILITY_PER_RANDOM_TICK,
        };
        if random_value >= transfer_probability {
            return;
        }

        let Some(tip_pos) = find_tip(
            world,
            speleothem,
            start,
            start_props,
            MAX_SEARCH_LENGTH_WHEN_CHECKING_DRIP_TYPE,
        ) else {
            return;
        };

        if source_block == &Block::MUD && fluid == DripFluid::Water {
            // Mud above a stalactite slowly turns to clay (renewable clay).
            let old_state = world.get_block_state(&source_pos);
            crate::block::blocks::farmland::push_entities_up(
                world,
                &source_pos,
                old_state,
                Block::CLAY.default_state,
            );
            world.set_block_state(
                &source_pos,
                Block::CLAY.default_state.id,
                BlockFlags::NOTIFY_ALL,
            );
            world.sync_world_event(WorldEvent::DripstoneDrip, tip_pos, 0);
        } else if let Some(cauldron_pos) =
            find_fillable_cauldron_below_stalactite_tip(world, &tip_pos, fluid)
        {
            world.sync_world_event(WorldEvent::DripstoneDrip, tip_pos, 0);
            let fall_distance = tip_pos.0.y - cauldron_pos.0.y;
            let delay = (50 + fall_distance).clamp(0, u16::MAX as i32) as u16;
            let cauldron_block = world.get_block(&cauldron_pos);
            world.schedule_block_tick(cauldron_block, cauldron_pos, delay, TickPriority::Normal);
        }
    }

    /// Vanilla `SpeleothemBlock.growStalactiteOrStalagmiteIfPossible` with the
    /// pointed-dripstone `canGrow` (dripstone block above the chain top and a
    /// water source two blocks above).
    fn grow_stalactite_or_stalagmite_if_possible(
        &self,
        world: &Arc<World>,
        speleothem: &Block,
        start: &BlockPos,
        start_props: &PointedDripstoneLikeProperties,
    ) {
        // Growth only implemented for pointed dripstone; sulfur spikes grow
        // on a different block that is not part of this data set.
        if speleothem != &Block::POINTED_DRIPSTONE {
            return;
        }
        if world.get_block(&start.up()) != &Block::DRIPSTONE_BLOCK {
            return;
        }
        let (fluid, fluid_state) = world.get_fluid_and_fluid_state(&start.up_height(2));
        if !fluid_state.is_source || !fluid.matches_type(&Fluid::WATER) {
            return;
        }

        let Some(tip_pos) = find_tip(world, speleothem, start, start_props, MAX_GROWTH_LENGTH)
        else {
            return;
        };
        let tip_state_id = world.get_block_state_id(&tip_pos);
        let tip_props = PointedDripstoneLikeProperties::from_state_id(tip_state_id);
        // `isFreeHangingStalactite`: hanging tip, not waterlogged.
        if tip_props.thickness != SpeleothemThickness::Tip || tip_props.waterlogged {
            return;
        }
        if !can_tip_grow(world, speleothem, &tip_pos, &tip_props) {
            return;
        }

        if rand::rng().random::<f64>() < 0.5 {
            grow(world, speleothem, &tip_pos, VerticalDirection::Down);
        } else {
            grow_stalagmite_below(world, speleothem, &tip_pos);
        }
    }
}

/// Vanilla `PointedDripstoneBlock.getFluidAboveStalactite` +
/// `findRootBlock`: walk up through the stalactite chain; the walk ends at
/// the first non-dripstone position, and the fluid is read one block ABOVE
/// that position (so the source has to sit two blocks above the chain top).
fn get_fluid_above_stalactite(
    world: &Arc<World>,
    speleothem: &Block,
    start: &BlockPos,
    start_props: &PointedDripstoneLikeProperties,
) -> Option<(BlockPos, DripFluid, &'static Block)> {
    if start_props.vertical_direction != VerticalDirection::Down {
        return None;
    }

    let mut probe = *start;
    let mut chain_end = None;
    for _ in 1..MAX_SEARCH_LENGTH_WHEN_CHECKING_DRIP_TYPE {
        probe = probe.up();
        if !world.is_in_build_limit(probe) {
            return None;
        }
        if world.get_block(&probe) != speleothem {
            chain_end = Some(probe);
            break;
        }
        let probe_props =
            PointedDripstoneLikeProperties::from_state_id(world.get_block_state_id(&probe));
        if probe_props.vertical_direction != start_props.vertical_direction {
            // Path broken by an oppositely-pointing speleothem.
            return None;
        }
    }
    let chain_end = chain_end?;

    let source_pos = chain_end.up();
    let source_block = world.get_block(&source_pos);
    if source_block == &Block::MUD && !world.dimension.water_evaporates {
        return Some((source_pos, DripFluid::Water, source_block));
    }
    let (fluid, fluid_state) = world.get_fluid_and_fluid_state(&source_pos);
    if fluid_state.is_source {
        if fluid.matches_type(&Fluid::WATER) {
            return Some((source_pos, DripFluid::Water, source_block));
        }
        if fluid.matches_type(&Fluid::LAVA) {
            return Some((source_pos, DripFluid::Lava, source_block));
        }
    }
    None
}

/// The fluid a stalactite tip at `tip` would drip into a cauldron below it,
/// vanilla `PointedDripstoneBlock.getCauldronFillFluidType`. Used by the
/// cauldron's scheduled tick.
pub(crate) fn get_cauldron_fill_fluid(world: &Arc<World>, tip: &BlockPos) -> Option<DripFluid> {
    let state_id = world.get_block_state_id(tip);
    let props = PointedDripstoneLikeProperties::from_state_id(state_id);
    get_fluid_above_stalactite(world, &Block::POINTED_DRIPSTONE, tip, &props)
        .map(|(_, fluid, _)| fluid)
}

/// Vanilla `SpeleothemBlock.findTip`: walk from `start` in the chain's tip
/// direction until a TIP-thickness block is found.
fn find_tip(
    world: &Arc<World>,
    speleothem: &Block,
    start: &BlockPos,
    start_props: &PointedDripstoneLikeProperties,
    max_steps: u32,
) -> Option<BlockPos> {
    if start_props.thickness == SpeleothemThickness::Tip {
        return Some(*start);
    }
    let mut probe = *start;
    for _ in 1..max_steps {
        probe = probe.down();
        if !world.is_in_build_limit(probe) {
            return None;
        }
        if world.get_block(&probe) != speleothem {
            return None;
        }
        let probe_props =
            PointedDripstoneLikeProperties::from_state_id(world.get_block_state_id(&probe));
        if probe_props.vertical_direction != start_props.vertical_direction {
            return None;
        }
        if probe_props.thickness == SpeleothemThickness::Tip {
            return Some(probe);
        }
    }
    None
}

/// Vanilla `PointedDripstoneBlock.findStalactiteTipAboveCauldron`: walk up
/// from a cauldron through blocks the drip can pass, looking for a
/// free-hanging stalactite tip.
pub(crate) fn find_stalactite_tip_above_cauldron(
    world: &Arc<World>,
    cauldron_pos: &BlockPos,
) -> Option<BlockPos> {
    let mut probe = *cauldron_pos;
    for _ in 1..MAX_SEARCH_LENGTH_BETWEEN_STALACTITE_TIP_AND_CAULDRON {
        probe = probe.up();
        if !world.is_in_build_limit(probe) {
            return None;
        }
        let probe_block = world.get_block(&probe);
        if probe_block.has_tag(&rocketmc_data::tag::Block::MINECRAFT_SPELEOTHEMS) {
            let props =
                PointedDripstoneLikeProperties::from_state_id(world.get_block_state_id(&probe));
            if props.vertical_direction == VerticalDirection::Down
                && props.thickness == SpeleothemThickness::Tip
                && !props.waterlogged
            {
                return Some(probe);
            }
            return None;
        }
        if !can_drip_through(world, &probe) {
            return None;
        }
    }
    None
}

/// Vanilla `AbstractCauldronBlock.canReceiveStalactiteDrip`.
pub(crate) fn can_receive_stalactite_drip(block: &Block, fluid: DripFluid) -> bool {
    if block == &Block::CAULDRON {
        return true;
    }
    block == &Block::WATER_CAULDRON && fluid == DripFluid::Water
}

/// Vanilla `PointedDripstoneBlock.findFillableCauldronBelowStalactiteTip`:
/// walk down from the tip through drip-transparent blocks looking for a
/// cauldron that accepts `fluid`.
fn find_fillable_cauldron_below_stalactite_tip(
    world: &Arc<World>,
    tip: &BlockPos,
    fluid: DripFluid,
) -> Option<BlockPos> {
    let mut probe = *tip;
    for _ in 1..MAX_SEARCH_LENGTH_BETWEEN_STALACTITE_TIP_AND_CAULDRON {
        probe = probe.down();
        if !world.is_in_build_limit(probe) {
            return None;
        }
        if can_receive_stalactite_drip(world.get_block(&probe), fluid) {
            return Some(probe);
        }
        if !can_drip_through(world, &probe) {
            return None;
        }
    }
    None
}

/// Vanilla `PointedDripstoneBlock.canDripThrough`: air always lets drips
/// through, solid-rendered blocks never do, fluids block, and otherwise no
/// collision shape may intersect the central 4×16×4 column.
fn can_drip_through(world: &World, pos: &BlockPos) -> bool {
    let state = world.get_block_state(pos);
    if state.is_air() {
        return true;
    }
    if state.is_solid_render() {
        return false;
    }
    let (_, fluid_state) = world.get_fluid_and_fluid_state(pos);
    if !fluid_state.is_empty {
        return false;
    }
    let required_space = BoundingBox::new_array(
        [6.0 / 16.0, 0.0, 6.0 / 16.0],
        [10.0 / 16.0, 1.0, 10.0 / 16.0],
    );
    !state
        .get_block_collision_shapes_at(pos)
        .any(|shape| shape.intersects(&required_space))
}

/// Vanilla `SpeleothemBlock.canTipGrow`: the position the tip would grow into
/// holds no fluid and is either air or an unmerged tip facing this one.
fn can_tip_grow(
    world: &World,
    speleothem: &Block,
    tip_pos: &BlockPos,
    tip_props: &PointedDripstoneLikeProperties,
) -> bool {
    let grow_pos = match tip_props.vertical_direction {
        VerticalDirection::Up => tip_pos.up(),
        VerticalDirection::Down => tip_pos.down(),
    };
    let (_, fluid_state) = world.get_fluid_and_fluid_state(&grow_pos);
    if !fluid_state.is_empty {
        return false;
    }
    let state = world.get_block_state(&grow_pos);
    if state.is_air() {
        return true;
    }
    is_unmerged_tip_with_direction(
        world,
        speleothem,
        &grow_pos,
        flip_dir(tip_props.vertical_direction),
    )
}

/// Vanilla `SpeleothemBlock.isUnmergedTipWithDirection`.
fn is_unmerged_tip_with_direction(
    world: &World,
    speleothem: &Block,
    pos: &BlockPos,
    direction: VerticalDirection,
) -> bool {
    if world.get_block(pos) != speleothem {
        return false;
    }
    let props = PointedDripstoneLikeProperties::from_state_id(world.get_block_state_id(pos));
    props.thickness == SpeleothemThickness::Tip && props.vertical_direction == direction
}

/// Vanilla `SpeleothemBlock.grow`: place a new TIP in `direction`, merging
/// with an opposing tip if one is already there.
fn grow(world: &Arc<World>, speleothem: &Block, from: &BlockPos, direction: VerticalDirection) {
    let target = match direction {
        VerticalDirection::Up => from.up(),
        VerticalDirection::Down => from.down(),
    };
    if is_unmerged_tip_with_direction(world, speleothem, &target, flip_dir(direction)) {
        create_merged_tips(world, speleothem, &target);
        return;
    }
    let state = world.get_block_state(&target);
    if state.is_air() || state.id.to_block_id() == rocketmc_data::BlockId::WATER {
        create_speleothem(
            world,
            speleothem,
            &target,
            direction,
            SpeleothemThickness::Tip,
        );
    }
}

/// Vanilla `SpeleothemBlock.createSpeleothem`, including the waterlogged flag
/// when growing into water.
fn create_speleothem(
    world: &Arc<World>,
    speleothem: &Block,
    pos: &BlockPos,
    direction: VerticalDirection,
    thickness: SpeleothemThickness,
) {
    let mut props = PointedDripstoneLikeProperties::default(speleothem);
    props.vertical_direction = direction;
    props.thickness = thickness;
    let (fluid, _) = world.get_fluid_and_fluid_state(pos);
    props.waterlogged = fluid.matches_type(&Fluid::WATER);
    world.set_block_state(pos, props.to_state_id(speleothem), BlockFlags::NOTIFY_ALL);
}

/// Vanilla `SpeleothemBlock.createMergedTips`: turn the opposing tip and its
/// neighbor into a merged `TIP_MERGE` pair (stalactite above, stalagmite
/// below).
fn create_merged_tips(world: &Arc<World>, speleothem: &Block, tip_pos: &BlockPos) {
    let props = PointedDripstoneLikeProperties::from_state_id(world.get_block_state_id(tip_pos));
    let (stalactite_pos, stalagmite_pos) = if props.vertical_direction == VerticalDirection::Up {
        (tip_pos.up(), *tip_pos)
    } else {
        (*tip_pos, tip_pos.down())
    };
    create_speleothem(
        world,
        speleothem,
        &stalactite_pos,
        VerticalDirection::Down,
        SpeleothemThickness::TipMerge,
    );
    create_speleothem(
        world,
        speleothem,
        &stalagmite_pos,
        VerticalDirection::Up,
        SpeleothemThickness::TipMerge,
    );
}

/// Vanilla `SpeleothemBlock.growStalagmiteBelow`: scan down from a stalactite
/// tip for an existing stalagmite tip to extend or a valid floor to start one
/// on.
fn grow_stalagmite_below(world: &Arc<World>, speleothem: &Block, tip_pos: &BlockPos) {
    let mut probe = *tip_pos;
    for _ in 0..STALAGMITE_SCAN_LENGTH {
        probe = probe.down();
        let (_, fluid_state) = world.get_fluid_and_fluid_state(&probe);
        if !fluid_state.is_empty {
            return;
        }
        if is_unmerged_tip_with_direction(world, speleothem, &probe, VerticalDirection::Up) {
            let props =
                PointedDripstoneLikeProperties::from_state_id(world.get_block_state_id(&probe));
            if can_tip_grow(world, speleothem, &probe, &props) {
                grow(world, speleothem, &probe, VerticalDirection::Up);
            }
            return;
        }
        // A valid placement needs a sturdy block (or standing speleothem)
        // below and no water beneath that. Vanilla grows from the block
        // below (`grow(pos.below(), UP)` places at `pos`).
        if can_support_dripstone(
            world.as_ref(),
            speleothem,
            &probe.down(),
            VerticalDirection::Down,
        ) && !world.get_fluid(&probe.down()).matches_type(&Fluid::WATER)
        {
            grow(world, speleothem, &probe.down(), VerticalDirection::Up);
            return;
        }
        if !can_drip_through(world, &probe) {
            return;
        }
    }
}

fn update_stalagmite(
    world: &Arc<World>,
    speleothem: &Block,
    stalagmite_len: u8,
    tip_pos: &BlockPos,
) {
    let block_above = world.get_block(&tip_pos.up());
    if block_above == speleothem {
        modify_dripstone_thickness_to(world, speleothem, tip_pos, SpeleothemThickness::TipMerge);
        modify_dripstone_thickness_to(
            world,
            speleothem,
            &tip_pos.up(),
            SpeleothemThickness::TipMerge,
        );
    } else {
        modify_dripstone_thickness_to(world, speleothem, tip_pos, SpeleothemThickness::Tip);
    }
    match stalagmite_len {
        2 => {
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(1),
                SpeleothemThickness::Frustum,
            );
        }
        3 => {
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(1),
                SpeleothemThickness::Frustum,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(2),
                SpeleothemThickness::Base,
            );
        }
        4 => {
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(1),
                SpeleothemThickness::Frustum,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(2),
                SpeleothemThickness::Middle,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(3),
                SpeleothemThickness::Base,
            );
        }
        5 => {
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(1),
                SpeleothemThickness::Frustum,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(2),
                SpeleothemThickness::Middle,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.down_height(3),
                SpeleothemThickness::Middle,
            );
        }
        _ => {}
    }
}

fn update_stalactite(
    world: &Arc<World>,
    speleothem: &Block,
    stalactite_len: u8,
    tip_pos: &BlockPos,
) {
    let block_below = world.get_block(&tip_pos.down());
    if block_below == speleothem {
        modify_dripstone_thickness_to(world, speleothem, tip_pos, SpeleothemThickness::TipMerge);
        modify_dripstone_thickness_to(
            world,
            speleothem,
            &tip_pos.down(),
            SpeleothemThickness::TipMerge,
        );
    } else {
        modify_dripstone_thickness_to(world, speleothem, tip_pos, SpeleothemThickness::Tip);
    }
    match stalactite_len {
        2 => {
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(1),
                SpeleothemThickness::Frustum,
            );
        }
        3 => {
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(1),
                SpeleothemThickness::Frustum,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(2),
                SpeleothemThickness::Base,
            );
        }
        4 => {
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(1),
                SpeleothemThickness::Frustum,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(2),
                SpeleothemThickness::Middle,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(3),
                SpeleothemThickness::Base,
            );
        }
        5 => {
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(1),
                SpeleothemThickness::Frustum,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(2),
                SpeleothemThickness::Middle,
            );
            modify_dripstone_thickness_to(
                world,
                speleothem,
                &tip_pos.up_height(3),
                SpeleothemThickness::Middle,
            );
        }
        _ => {}
    }
}

fn get_stalagmite_or_stalactite_len_and_dir_from_tip_pos(
    world: &Arc<World>,
    speleothem: &Block,
    position: &BlockPos,
    block_state_id: BlockStateId,
) -> (u8, VerticalDirection) {
    let props = PointedDripstoneLikeProperties::from_state_id(block_state_id);

    let mut dripstone_len = 1;
    let mut next_dripstone_pos = offset_pos_by_vertical_dir(position, props.vertical_direction);
    // We don't care if it's longer than 5 blocks because of how the thickness system works.
    while dripstone_len < 5 {
        if world.get_block(&next_dripstone_pos) != speleothem {
            break;
        }
        next_dripstone_pos =
            offset_pos_by_vertical_dir(&next_dripstone_pos, props.vertical_direction);
        dripstone_len += 1;
    }
    (dripstone_len, props.vertical_direction)
}

fn can_place_at_pos(
    block_accessor: &dyn BlockAccessor,
    speleothem: &Block,
    position: &BlockPos,
    placing_direction: Option<BlockDirection>,
    player_option: Option<&Player>,
) -> bool {
    let Some(support_block_vertical_direction) = get_support_block_vertical_direction(
        block_accessor,
        speleothem,
        position,
        placing_direction,
        player_option,
    ) else {
        return false;
    };
    let support_pos = match support_block_vertical_direction {
        VerticalDirection::Up => position.up(),
        VerticalDirection::Down => position.down(),
    };
    can_support_dripstone(
        block_accessor,
        speleothem,
        &support_pos,
        support_block_vertical_direction,
    )
}

fn get_support_block_vertical_direction(
    block_accessor: &dyn BlockAccessor,
    speleothem: &Block,
    position: &BlockPos,
    placing_direction_wrapper: Option<BlockDirection>,
    player_option: Option<&Player>,
) -> Option<VerticalDirection> {
    let Some(placing_direction) = placing_direction_wrapper else {
        let (block, state) = block_accessor.get_block_and_state(position);
        if block != speleothem {
            return None;
        }
        let props = PointedDripstoneLikeProperties::from_state_id(state.id);
        return Some(flip_dir(props.vertical_direction));
    };
    match block_direction_to_vertical_direction(placing_direction) {
        Some(ver_dir) => match ver_dir {
            VerticalDirection::Up => {
                if can_support_dripstone(
                    block_accessor,
                    speleothem,
                    &position.up(),
                    VerticalDirection::Up,
                ) {
                    return Some(VerticalDirection::Up);
                } else if can_support_dripstone(
                    block_accessor,
                    speleothem,
                    &position.down(),
                    VerticalDirection::Down,
                ) {
                    return Some(VerticalDirection::Down);
                }
                None
            }
            VerticalDirection::Down => {
                if can_support_dripstone(
                    block_accessor,
                    speleothem,
                    &position.down(),
                    VerticalDirection::Down,
                ) {
                    return Some(VerticalDirection::Down);
                } else if can_support_dripstone(
                    block_accessor,
                    speleothem,
                    &position.up(),
                    VerticalDirection::Up,
                ) {
                    return Some(VerticalDirection::Up);
                }
                None
            }
        },
        None => player_option.map_or(Some(VerticalDirection::Up), |player| {
            let (_, pitch) = player.rotation();
            let (can_place_above, can_place_below) = (
                can_support_dripstone(
                    block_accessor,
                    speleothem,
                    &position.up(),
                    VerticalDirection::Up,
                ),
                can_support_dripstone(
                    block_accessor,
                    speleothem,
                    &position.down(),
                    VerticalDirection::Down,
                ),
            );
            match (can_place_above, can_place_below) {
                (true, true) => {
                    if pitch > 0.0 {
                        Some(VerticalDirection::Down)
                    } else {
                        Some(VerticalDirection::Up)
                    }
                }
                (false, false) => None,
                (true, false) => Some(VerticalDirection::Up),
                (false, true) => Some(VerticalDirection::Down),
            }
        }),
    }
}

fn can_support_dripstone(
    block_accessor: &dyn BlockAccessor,
    speleothem: &Block,
    support_pos: &BlockPos,
    support_dir: VerticalDirection,
) -> bool {
    let (support_block, support_state) = block_accessor.get_block_and_state(support_pos);
    if support_block == speleothem {
        let props = PointedDripstoneLikeProperties::from_state_id(support_state.id);
        return props.vertical_direction == flip_dir(support_dir);
    }
    let face = match support_dir {
        VerticalDirection::Up => BlockDirection::Down,
        VerticalDirection::Down => BlockDirection::Up,
    };
    support_state.is_side_solid(face)
}

fn modify_dripstone_thickness_to(
    world: &Arc<World>,
    speleothem: &Block,
    pos: &BlockPos,
    new_thickness: SpeleothemThickness,
) {
    let (block, support_block_state_id) = world.get_block_and_state_id(pos);

    if block != speleothem {
        return;
    }
    let mut support_props = PointedDripstoneLikeProperties::from_state_id(support_block_state_id);
    if support_props.thickness == new_thickness {
        return;
    }
    support_props.thickness = new_thickness;
    world.set_block_state(
        pos,
        support_props.to_state_id(speleothem),
        BlockFlags::empty(),
    );
}

fn offset_pos_by_vertical_dir(pos: &BlockPos, ver_dir: VerticalDirection) -> BlockPos {
    match ver_dir {
        VerticalDirection::Up => pos.down(),
        VerticalDirection::Down => pos.up(),
    }
}

const fn block_direction_to_vertical_direction(dir: BlockDirection) -> Option<VerticalDirection> {
    match dir {
        BlockDirection::Up => Some(VerticalDirection::Up),
        BlockDirection::Down => Some(VerticalDirection::Down),
        _ => None,
    }
}

fn flip_dir(dir: VerticalDirection) -> VerticalDirection {
    if dir == VerticalDirection::Up {
        return VerticalDirection::Down;
    }
    VerticalDirection::Up
}
