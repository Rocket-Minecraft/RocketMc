use super::flowing_trait::FlowingFluid;
use crate::{
    block::{
        FluidMetadata,
        blocks::fire::{fire::FireBlock, soul_fire::SoulFireBlock},
        fluid::FluidBehaviour,
    },
    entity::EntityBase,
    world::World,
};
use rocketmc_data::{
    Block, BlockDirection, BlockState, BlockStateId,
    damage::DamageType,
    fluid::{EnumVariants, Falling, Fluid, FluidProperties},
    tag::{self, Taggable},
    world::WorldEvent,
};
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::{vector2::Vector2, vector3::Vector3};
use rocketmc_world::{tick::TickPriority, world::BlockFlags};
use std::sync::Arc;
type FlowingFluidProperties = rocketmc_data::fluid::FlowingWaterLikeFluidProperties;

pub struct FlowingLava;

impl FluidMetadata for FlowingLava {
    fn ids() -> Box<[u16]> {
        [Fluid::FLOWING_LAVA.id].into()
    }
}

impl FlowingLava {
    fn can_spread_fire_around(world: &Arc<World>, pos: &BlockPos) -> bool {
        let spread_radius = world
            .level_info
            .load()
            .game_rules
            .fire_spread_radius_around_player;

        if spread_radius == -1 {
            return true;
        }
        if spread_radius <= 0 {
            return false;
        }

        let target = Vector3::new(f64::from(pos.0.x), f64::from(pos.0.y), f64::from(pos.0.z));
        let max_distance_sq = (spread_radius as f64).powi(2);
        world.players.load().iter().any(|player| {
            !player.is_spectator()
                && player
                    .get_entity()
                    .pos
                    .load()
                    .squared_distance_to_vec(&target)
                    < max_distance_sq
        })
    }

    fn is_flammable(world: &Arc<World>, pos: &BlockPos) -> bool {
        world
            .get_block_state_if_loaded(pos)
            .is_some_and(BlockState::burnable)
    }

    fn has_flammable_neighbours(world: &Arc<World>, pos: &BlockPos) -> bool {
        BlockDirection::all()
            .iter()
            .any(|dir| Self::is_flammable(world, &pos.offset(dir.to_offset())))
    }

    fn can_resolve_fire_state_without_loading(world: &Arc<World>, pos: &BlockPos) -> bool {
        let (x, z) = (pos.0.x, pos.0.z);
        let loaded = |x: i32, z: i32| world.level.is_chunk_loaded(&Vector2::new(x >> 4, z >> 4));

        loaded(x, z)
            && (x & 15 != 0 || loaded(x - 1, z))
            && (x & 15 != 15 || loaded(x + 1, z))
            && (z & 15 != 0 || loaded(x, z - 1))
            && (z & 15 != 15 || loaded(x, z + 1))
    }

    fn ignite_fire_if_possible(world: &Arc<World>, fire_pos: &BlockPos, state_pos: &BlockPos) {
        if !Self::can_resolve_fire_state_without_loading(world, state_pos) {
            return;
        }

        let fire_state_id = if SoulFireBlock::is_soul_base(world.get_block(&state_pos.down())) {
            Block::SOUL_FIRE.default_state.id
        } else {
            FireBlock.get_state_for_position(world.as_ref(), &Block::FIRE, state_pos)
        };
        world.set_block_state(fire_pos, fire_state_id, BlockFlags::NOTIFY_ALL);
    }

    fn receive_neighbor_fluids(world: &Arc<World>, block_pos: &BlockPos) -> bool {
        // Logic to determine if we should replace the fluid with any of (cobble, obsidian, stone, etc.)
        let below_is_soul_soil = world
            .get_block(&block_pos.offset(BlockDirection::Down.to_offset()))
            == &Block::SOUL_SOIL;
        let is_still = world.get_block_state_id(block_pos) == Block::LAVA.default_state.id;

        // Vanilla `LiquidBlock.shouldSpreadLiquid` scans the fluid at the
        // positions above and to the four sides (`POSSIBLE_FLOW_DIRECTIONS`
        // holds DOWN, SOUTH, NORTH, EAST, WEST and inverts each, so the
        // position *below* is never checked). The `Down` skip below is that
        // inversion, not a missing direction.
        for dir in BlockDirection::all() {
            if dir == BlockDirection::Down {
                continue;
            }

            let neighbor_pos = block_pos.offset(dir.to_offset());
            if world
                .get_fluid(&neighbor_pos)
                .has_tag(&rocketmc_data::tag::Fluid::MINECRAFT_WATER)
            {
                let block = if is_still {
                    Block::OBSIDIAN
                } else {
                    Block::COBBLESTONE
                };
                world.set_block_state(block_pos, block.default_state.id, BlockFlags::NOTIFY_ALL);
                world.sync_world_event(WorldEvent::LavaFizz, *block_pos, 0);
                return false;
            }
            if below_is_soul_soil && world.get_block(&neighbor_pos) == &Block::BLUE_ICE {
                if let Some(server) = world.server.upgrade() {
                    let mut event =
                        crate::plugin::api::events::block::block_form::BlockFormEvent::new(
                            *block_pos,
                            &Block::BASALT,
                        );
                    server.plugin_manager.fire_blocking(&server, &mut event);
                    if event.cancelled {
                        return false;
                    }
                }
                world.set_block_state(
                    block_pos,
                    Block::BASALT.default_state.id,
                    BlockFlags::NOTIFY_ALL,
                );
                world.sync_world_event(WorldEvent::LavaFizz, *block_pos, 0);
                return false;
            }
        }
        true
    }
}

const LAVA_FLOW_SPEED_NETHER: u16 = 10;
const LAVA_FLOW_SPEED_SLOW: u16 = 30;

impl FluidBehaviour for FlowingLava {
    fn placed(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        state_id: BlockStateId,
        block_pos: &BlockPos,
        old_state_id: BlockStateId,
        _notify: bool,
    ) {
        if old_state_id != state_id && Self::receive_neighbor_fluids(world, block_pos) {
            let flow_speed = self.get_flow_speed(world);
            world.schedule_fluid_tick(fluid, *block_pos, flow_speed, TickPriority::Normal);
        }
    }

    fn on_scheduled_tick(&self, world: &Arc<World>, _fluid: &Fluid, block_pos: &BlockPos) {
        Self.on_scheduled_tick_internal(world, &Fluid::FLOWING_LAVA, block_pos);
    }

    fn on_neighbor_update(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        block_pos: &BlockPos,
        _notify: bool,
    ) {
        if Self::receive_neighbor_fluids(world, block_pos) {
            let flow_speed = self.get_flow_speed(world);
            world.schedule_fluid_tick(fluid, *block_pos, flow_speed, TickPriority::Normal);
        }
    }

    fn on_entity_collision(&self, entity: &dyn EntityBase) {
        // No block known here: the entity's own block stands in as the combuster.
        let pos = entity.get_entity().block_pos.load();
        lava_burn(entity, &pos);
    }

    fn on_entity_collision_at(&self, entity: &dyn EntityBase, pos: &BlockPos) {
        lava_burn(entity, pos);
    }

    fn random_tick(&self, _fluid: &Fluid, world: &Arc<World>, block_pos: &BlockPos) {
        if !Self::can_spread_fire_around(world, block_pos) {
            return;
        }

        let passes = rand::random_range(0..3);
        if passes > 0 {
            let mut test_pos = *block_pos;

            for _ in 0..passes {
                test_pos = test_pos.offset(Vector3::new(
                    rand::random_range(-1..=1),
                    1,
                    rand::random_range(-1..=1),
                ));

                let Some(state_id) = world.get_block_state_id_if_loaded(&test_pos) else {
                    return;
                };

                let (block, state) = BlockState::from_id_with_block(state_id);
                if state.is_air() {
                    if Self::has_flammable_neighbours(world, &test_pos) {
                        Self::ignite_fire_if_possible(world, &test_pos, &test_pos);
                        return;
                    }
                } else if block.has_tag(&tag::Block::MINECRAFT_BLOCKS_LAVA_FIRE_SPREAD) {
                    return;
                }
            }
        } else {
            for _ in 0..3 {
                let test_pos = block_pos.offset(Vector3::new(
                    rand::random_range(-1..=1),
                    0,
                    rand::random_range(-1..=1),
                ));

                let Some(test_state) = world.get_block_state_if_loaded(&test_pos) else {
                    return;
                };

                let above_pos = test_pos.up();
                if test_state.burnable()
                    && world
                        .get_block_state_if_loaded(&above_pos)
                        .is_some_and(BlockState::is_air)
                {
                    Self::ignite_fire_if_possible(world, &above_pos, &test_pos);
                }
            }
        }
    }
}

impl FlowingFluid for FlowingLava {
    fn get_level_decrease_per_block(&self, world: &World) -> i32 {
        if world.dimension.fast_lava { 1 } else { 2 }
    }

    /// Vanilla `LavaFluid.beforeDestroyingBlock`: the block being washed
    /// away is not dropped, the lava just fizzes (level event 1501).
    fn before_destroying_block(&self, world: &Arc<World>, pos: &BlockPos) {
        world.sync_world_event(WorldEvent::LavaFizz, *pos, 0);
    }

    fn get_flow_speed(&self, world: &World) -> u16 {
        // EnvironmentAttributes.FAST_LAVA
        if world.dimension.fast_lava {
            LAVA_FLOW_SPEED_NETHER
        } else {
            LAVA_FLOW_SPEED_SLOW
        }
    }

    fn get_max_flow_distance(&self, world: &World) -> i32 {
        // Vanilla `LavaFluid.getSlopeFindDistance`: fast (nether) lava searches
        // 4 blocks for a hole, slow lava 2. Water uses 4 for both.
        if world.dimension.fast_lava { 4 } else { 2 }
    }

    /// Determines if lava can convert to source blocks based on game rules.
    fn can_convert_to_source(&self, world: &Arc<World>) -> bool {
        world.level_info.load().game_rules.lava_source_conversion
    }

    /// Vanilla `LavaFluid.getSpreadDelay`: while the lava level is rising
    /// (neither the old nor the new state falling, and the new state taller
    /// than the old), the re-scheduled tick is delayed four times as long,
    /// 75% of the time — rising lava visibly lags behind its sideways spread.
    fn get_spread_delay(
        &self,
        world: &World,
        _pos: &BlockPos,
        old_props: &FlowingFluidProperties,
        new_props: &FlowingFluidProperties,
    ) -> u16 {
        let base = self.get_flow_speed(world);
        let old_level = i32::from(old_props.level.to_index()) + 1;
        let new_level = i32::from(new_props.level.to_index()) + 1;
        if old_props.falling != Falling::True
            && new_props.falling != Falling::True
            && new_level > old_level
            && rand::random_range(0..4) != 0
        {
            base * 4
        } else {
            base
        }
    }

    fn spread_to(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        from_pos: &BlockPos,
        pos: &BlockPos,
        state_id: BlockStateId,
    ) {
        let new_props = FlowingFluidProperties::from_state_id(state_id, fluid);
        let current_state_id = world.get_block_state_id(pos);
        let block = Block::from_state_id(current_state_id);

        // Vanilla `LavaFluid.spreadTo`: only a DOWNWARD spread onto water is
        // special. Lava over a water block turns it into stone; over a
        // waterlogged block (not a `LiquidBlock`) nothing is placed. Either way
        // it fizzes and the lava does not enter. Keyed on the direction, not on
        // the spread state: a sideways spread into a column with lava above is
        // also level 8 + falling and must not take this path.
        if *pos == from_pos.down() && world.get_fluid(pos).has_tag(&tag::Fluid::MINECRAFT_WATER) {
            if block == &Block::WATER {
                world.set_block_state(pos, Block::STONE.default_state.id, BlockFlags::NOTIFY_ALL);
            }
            world.sync_world_event(WorldEvent::LavaFizz, *pos, 0);
            return;
        }

        // Don't flow into waterlogged blocks
        if block.is_waterlogged(current_state_id) {
            return;
        }

        // Delegate quiescence, replacement and scheduling to the shared helper
        self.apply_spread(world, fluid, from_pos, pos, state_id, new_props);
    }
}

/// Lava ignites (firing `EntityCombustByBlockEvent` with the lava block) and damages.
fn lava_burn(entity: &dyn EntityBase, pos: &BlockPos) {
    let base_entity = entity.get_entity();
    if !base_entity.is_fire_immune() {
        entity.set_on_fire_for_by_block(15.0, *pos);

        // Also apply lava damage
        base_entity.damage(entity, 4.0, DamageType::LAVA);
    }
}
