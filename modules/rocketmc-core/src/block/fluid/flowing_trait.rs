use super::{pathfinder, physics};
use crate::world::World;
use rocketmc_data::{
    Block, BlockDirection, BlockStateId,
    fluid::{EnumVariants, Falling, Fluid, FluidProperties, Level},
};
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::{tick::TickPriority, world::BlockFlags};
use std::sync::Arc;

/// The block a fluid event reports: the base (still) block of the fluid
/// family, so water spreads report `minecraft:water` and lava `minecraft:lava`.
const fn fluid_block(fluid: &Fluid) -> &'static Block {
    if fluid.id == Fluid::LAVA.id || fluid.id == Fluid::FLOWING_LAVA.id {
        &Block::LAVA
    } else {
        &Block::WATER
    }
}

pub type FlowingFluidProperties = rocketmc_data::fluid::FlowingWaterLikeFluidProperties;

#[allow(async_fn_in_trait)]
pub trait FlowingFluid: Send + Sync {
    fn get_level_decrease_per_block(&self, world: &World) -> i32;
    fn get_flow_speed(&self, world: &World) -> u16;

    /// Vanilla `FlowingFluid.beforeDestroyingBlock`: called when the fluid is
    /// about to spread over a replaceable block. The default (water)
    /// implementation drops the block's resources silently - no block-break
    /// sound or particles. Lava overrides it with a fizz instead.
    fn before_destroying_block(&self, world: &Arc<World>, pos: &BlockPos) {
        let block = world.get_block(pos);
        let state = world.get_block_state(pos);
        let params = crate::world::loot::LootContextParameters {
            world: Some(world),
            block_state: Some(state),
            position: Some(pos.to_f64()),
            ..Default::default()
        };
        crate::block::drop_loot(world, block, pos, false, &params);
    }

    fn get_source(&self, fluid: &Fluid, falling: bool) -> FlowingFluidProperties {
        let mut source_props = FlowingFluidProperties::default(fluid);
        source_props.level = Level::L8;
        source_props.falling = if falling {
            Falling::True
        } else {
            Falling::False
        };
        source_props
    }

    fn get_flowing(&self, fluid: &Fluid, level: Level, falling: bool) -> FlowingFluidProperties {
        let mut flowing_props = FlowingFluidProperties::default(fluid);
        flowing_props.level = level;
        flowing_props.falling = if falling {
            Falling::True
        } else {
            Falling::False
        };
        flowing_props
    }

    fn get_max_flow_distance(&self, world: &World) -> i32;
    fn can_convert_to_source(&self, world: &Arc<World>) -> bool;

    /// Vanilla `FlowingFluid.getSpreadDelay`: the delay for re-scheduling a
    /// fluid's tick after its own state changed. The default (water's)
    /// implementation is the plain tick delay; lava overrides it.
    fn get_spread_delay(
        &self,
        world: &World,
        _pos: &BlockPos,
        _old_props: &FlowingFluidProperties,
        _new_props: &FlowingFluidProperties,
    ) -> u16 {
        self.get_flow_speed(world)
    }

    /// Returns true if `state_id` represents the given fluid — either as a direct fluid state
    /// or as a waterlogged block (when the fluid is water-type).
    fn has_fluid_at(&self, fluid: &Fluid, state_id: BlockStateId) -> bool {
        self.get_effective_props(fluid, state_id).is_some()
    }

    /// Returns correct fluid properties for a state, treating waterlogged blocks as water sources
    /// (level 8, non-falling). Returns `None` if the state doesn't contain this fluid.
    fn get_effective_props(
        &self,
        fluid: &Fluid,
        state_id: BlockStateId,
    ) -> Option<FlowingFluidProperties> {
        if fluid.states.iter().any(|s| s.block_state_id == state_id) {
            return Some(FlowingFluidProperties::from_state_id(state_id, fluid));
        }
        if fluid.id == Fluid::FLOWING_WATER.id || fluid.id == Fluid::WATER.id {
            let block = Block::from_state_id(state_id);
            if block.is_waterlogged(state_id) {
                return Some(self.get_source(fluid, false));
            }
        }
        None
    }

    /// Core fluid tick handler that updates fluid state and triggers spreading.
    ///
    /// Processes scheduled fluid ticks by:
    /// 1. Validating the block contains fluid
    /// 2. Updating non-source fluid levels based on neighbors
    /// 3. Triggering fluid spread to adjacent positions
    ///
    /// Sources (level 8, non-falling) always spread without state changes.
    fn on_scheduled_tick_internal(&self, world: &Arc<World>, fluid: &Fluid, block_pos: &BlockPos) {
        let current_block_state_id = world.get_block_state_id(block_pos);
        let block = Block::from_state_id(current_block_state_id);

        if !self.has_fluid_at(fluid, current_block_state_id) {
            return;
        }

        let waterlogged = block.is_waterlogged(current_block_state_id);
        let Some(current_fluid_state) = self.get_effective_props(fluid, current_block_state_id)
        else {
            return;
        };
        let is_source =
            current_fluid_state.level == Level::L8 && current_fluid_state.falling != Falling::True;
        let state_for_spreading: FlowingFluidProperties;

        // Update state if non-source
        if !is_source && !waterlogged {
            let mut new_fluid_state = self.get_new_liquid(world, fluid, block_pos);
            let computed_state_id = new_fluid_state
                .as_ref()
                .map_or(Block::AIR.default_state.id, |state| {
                    state.to_state_id(fluid)
                });

            if computed_state_id != current_block_state_id
                && let Some(server) = world.server.upgrade()
            {
                let mut event = crate::plugin::api::events::block::fluid_level_change::FluidLevelChangeEvent::new(
                    *block_pos,
                    world.clone(),
                    computed_state_id,
                );
                server.plugin_manager.fire_blocking(&server, &mut event);
                if event.cancelled {
                    return;
                }
                if event.new_state_id != computed_state_id {
                    // A handler's replacement that is not this fluid is placed and ends the flow.
                    if !self.has_fluid_at(fluid, event.new_state_id) {
                        world.set_block_state(
                            block_pos,
                            event.new_state_id,
                            BlockFlags::NOTIFY_ALL,
                        );
                        return;
                    }
                    new_fluid_state = self.get_effective_props(fluid, event.new_state_id);
                }
            }

            if let Some(new_state) = new_fluid_state {
                let new_state_id = new_state.to_state_id(fluid);

                if new_state_id != current_block_state_id {
                    world.set_block_state(block_pos, new_state_id, BlockFlags::NOTIFY_ALL);

                    // Schedule next tick for this position; vanilla re-schedules
                    // with `getSpreadDelay`, which lava slows down further while
                    // its level is rising.
                    let tick_delay =
                        self.get_spread_delay(world, block_pos, &current_fluid_state, &new_state);
                    world.schedule_fluid_tick(fluid, *block_pos, tick_delay, TickPriority::Normal);
                }

                // Use the new state for spreading
                state_for_spreading = new_state;
            } else {
                if !waterlogged {
                    world.set_block_state(
                        block_pos,
                        Block::AIR.default_state.id,
                        BlockFlags::NOTIFY_ALL,
                    );
                }
                return; // Don't spread if fluid is gone
            }
        } else {
            // Sources use their current state
            state_for_spreading = current_fluid_state;
        }

        // Then, spread using the appropriate state
        self.try_flow(world, fluid, block_pos, &state_for_spreading);
    }

    /// Attempts to flow fluid from a position, prioritizing downward flow.
    ///
    /// Flow priority:
    /// 1. Down - if space below, create falling fluid (level 8)
    /// 2. Sides - spread horizontally using pathfinding
    ///
    /// A block with 3+ adjacent sources also spreads to its sides when it can
    /// flow down, whether or not the block itself is a source.
    fn try_flow(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        block_pos: &BlockPos,
        props: &FlowingFluidProperties,
    ) {
        let below_pos = block_pos.down();
        let source_state = world.get_block_state(block_pos);
        let below_state = world.get_block_state(&below_pos);
        let below_block = Block::from_state_id(below_state.id);
        let is_hole = physics::can_maybe_pass_through(
            source_state,
            block_pos,
            below_state,
            &below_pos,
            fluid,
            BlockDirection::Down,
        ) && physics::can_be_replaced(
            below_state,
            below_block,
            fluid,
            Some(BlockDirection::Down),
        );

        // Try to flow down first
        if is_hole {
            let falling_props = self.get_flowing(fluid, Level::L8, true);
            self.spread_to(
                world,
                fluid,
                block_pos,
                &below_pos,
                falling_props.to_state_id(fluid),
            );

            // Vanilla `FlowingFluid.spread`: after spreading down, a block with
            // three or more source neighbours also spreads to its sides —
            // regardless of whether the block itself is a source.
            if self.count_source_neighbors(world, fluid, block_pos) >= 3 {
                self.flow_to_sides(world, fluid, block_pos, props);
            }
            return;
        }

        // Vanilla only spreads sideways from a non-source fluid state when
        // the block below is not already a same-fluid downward hole.
        let below_is_hole =
            physics::is_hole(source_state, block_pos, below_state, &below_pos, fluid);
        let is_source = props.level == Level::L8 && props.falling == Falling::False;
        if is_source || !below_is_hole {
            self.flow_to_sides(world, fluid, block_pos, props);
        }
    }

    fn count_source_neighbors(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        block_pos: &BlockPos,
    ) -> i32 {
        let mut count = 0;
        for direction in [
            BlockDirection::North,
            BlockDirection::South,
            BlockDirection::West,
            BlockDirection::East,
        ] {
            let neighbor_pos = block_pos.offset(direction.to_offset());
            let neighbor_id = world.get_block_state_id(&neighbor_pos);
            if self
                .get_effective_props(fluid, neighbor_id)
                .is_some_and(|p| p.level == Level::L8 && p.falling == Falling::False)
            {
                count += 1;
            }
        }
        count
    }

    /// Calculates the new fluid state for a position based on neighbors and environment.
    ///
    /// Priority order:
    /// 1. Sources remain unchanged
    /// 2. Infinite source formation (2+ adjacent sources + solid/source below)
    /// 3. Fluid above forces falling state (level 8, falling)
    /// 4. Standard flow calculation from highest neighbor minus dropoff
    ///
    /// # Returns
    /// New fluid properties, or None if fluid should drain
    fn get_new_liquid(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        block_pos: &BlockPos,
    ) -> Option<FlowingFluidProperties> {
        let current_state_id = world.get_block_state_id(block_pos);
        let current_state = world.get_block_state(block_pos);

        // Sources never change. Vanilla `getNewLiquid` derives the new state
        // only from same-type neighbours, so the early return must not try to
        // decode a foreign fluid's state here (water spreading into a lava
        // position must not read the lava's level as if it were water).
        if let Some(current_props) = self.get_effective_props(fluid, current_state_id)
            && current_props.level == Level::L8
            && current_props.falling != Falling::True
        {
            return Some(current_props);
        }

        // First: check horizontal neighbors for infinite source formation
        let mut highest_neighbor = 0;
        let mut neighbor_source_count = 0;
        for direction in [
            BlockDirection::North,
            BlockDirection::South,
            BlockDirection::West,
            BlockDirection::East,
        ] {
            let neighbor_pos = block_pos.offset(direction.to_offset());
            let neighbor_state = world.get_block_state(&neighbor_pos);
            if !physics::can_pass_through_wall(
                current_state,
                block_pos,
                neighbor_state,
                &neighbor_pos,
                direction,
            ) {
                continue;
            }
            let Some(neighbor_props) = self.get_effective_props(fluid, neighbor_state.id) else {
                continue;
            };

            // Count horizontal non-falling sources for infinite source formation
            if neighbor_props.level == Level::L8 && neighbor_props.falling == Falling::False {
                neighbor_source_count += 1;
            }

            // Falling water from the side counts as level 8
            let neighbor_level = if neighbor_props.falling == Falling::True {
                8
            } else {
                i32::from(neighbor_props.level.to_index()) + 1
            };

            highest_neighbor = highest_neighbor.max(neighbor_level);
        }

        // Attempt infinite source formation first
        if self.can_convert_to_source(world) && neighbor_source_count >= 2 {
            let below_pos = block_pos.down();
            let below_state = world.get_block_state(&below_pos);
            let below_state_id = below_state.id;

            // Check if block below is a stable source of the same fluid
            let below_is_same_source = self
                .get_effective_props(fluid, below_state_id)
                .is_some_and(|p| p.level == Level::L8 && p.falling == Falling::False);

            // If the block below is solid (solid block) or a source of same fluid, form a source here.
            if below_is_same_source || below_state.is_solid_block() {
                return Some(self.get_source(fluid, false));
            }
            // Otherwise continue to standard falling/flowing logic
        }

        // Then: if there's water above, this block is ALWAYS level 8, falling=true
        let above_pos = block_pos.up();
        let above_state = world.get_block_state(&above_pos);

        if self.has_fluid_at(fluid, above_state.id)
            && physics::can_pass_through_wall(
                current_state,
                block_pos,
                above_state,
                &above_pos,
                BlockDirection::Up,
            )
        {
            return Some(self.get_flowing(fluid, Level::L8, true));
        }

        // Standard flowing calculation
        let drop_off = self.get_level_decrease_per_block(world);
        let new_level = highest_neighbor - drop_off;

        if new_level <= 0 {
            None
        } else {
            Some(self.get_flowing(fluid, Level::from_index(new_level as u16 - 1), false))
        }
    }

    /// Core spread logic with quiescence checks and state updates.
    ///
    /// Implements:
    /// - Quiescence: prevents unnecessary updates (e.g., source blocks, lower levels)
    /// - Infinite source formation checks (before and after placement)
    /// - Block replacement for non-fluid blocks
    /// - Fluid tick scheduling for non-source blocks
    ///
    /// Called by `spread_to` implementations after fluid-specific pre-checks.
    fn apply_spread(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        from_pos: &BlockPos,
        pos: &BlockPos,
        state_id: BlockStateId,
        new_props: FlowingFluidProperties,
    ) {
        let current_state_id = world.get_block_state_id(pos);
        if let Some(current_props) = self.get_effective_props(fluid, current_state_id) {
            let current_level = i32::from(current_props.level.to_index()) + 1;
            let new_level = i32::from(new_props.level.to_index()) + 1;
            let current_is_source =
                current_props.level == Level::L8 && current_props.falling == Falling::False;
            let new_is_source = new_props.level == Level::L8 && new_props.falling == Falling::False;

            // Never overwrite a source with anything
            if current_is_source {
                return;
            }

            // Check for infinite source formation before quiescence checks
            if !current_is_source && self.can_convert_to_source(world) {
                let should_convert = self.check_infinite_source_formation(world, fluid, pos);

                if should_convert {
                    let source_props = self.get_source(fluid, false);
                    let source_state_id = source_props.to_state_id(fluid);
                    world.set_block_state(pos, source_state_id, BlockFlags::NOTIFY_ALL);

                    // Sources don't need ticks
                    return;
                }
            }

            // If new is a source, always accept it
            if new_is_source {
                // Continue to set state below
            } else if current_props.falling == new_props.falling {
                // Same falling state - check level
                if new_level <= current_level {
                    return;
                }
            }
        } else {
            // Vanilla `FlowingFluid.spreadTo`: a replaceable non-air block is
            // destroyed via `beforeDestroyingBlock` (water drops the block's
            // resources silently; lava fizzes) - never with the full
            // block-break sound and particles of `break_block`.
            let block = world.get_block(pos);
            if block.id != Block::AIR.id {
                self.before_destroying_block(world, pos);
            }
        }

        let mut event = crate::plugin::api::events::block::block_from_to::BlockFromToEvent::new(
            *from_pos,
            *pos,
            fluid_block(fluid),
        );
        if let Some(server) = world.server.upgrade() {
            server.plugin_manager.fire_blocking(&server, &mut event);
        }
        if event.cancelled {
            return;
        }

        world.set_block_state(pos, state_id, BlockFlags::NOTIFY_ALL);

        // Check for infinite source formation after placing new fluid
        if self.can_convert_to_source(world) {
            let should_convert = self.check_infinite_source_formation(world, fluid, pos);

            if should_convert {
                let source_props = self.get_source(fluid, false);
                let source_state_id = source_props.to_state_id(fluid);
                world.set_block_state(pos, source_state_id, BlockFlags::NOTIFY_ALL);

                // Sources don't need ticks
                return;
            }
        }

        // Only schedule tick if not a source
        let is_source = new_props.level == Level::L8 && new_props.falling == Falling::False;

        if !is_source {
            let tick_delay = self.get_flow_speed(world);
            world.schedule_fluid_tick(fluid, *pos, tick_delay, TickPriority::Normal);
        }
    }

    /// Checks if infinite source formation conditions are met.
    ///
    /// Requirements:
    /// - 2+ horizontally adjacent source blocks (level 8, non-falling)
    /// - Block below is either solid OR a source of the same fluid
    ///
    /// # Returns
    /// `true` if position should convert to a source block
    fn check_infinite_source_formation(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        pos: &BlockPos,
    ) -> bool {
        // Count adjacent horizontal source blocks
        let mut source_count = 0;
        for direction in [
            BlockDirection::North,
            BlockDirection::South,
            BlockDirection::West,
            BlockDirection::East,
        ] {
            let neighbor_pos = pos.offset(direction.to_offset());
            let neighbor_state_id = world.get_block_state_id(&neighbor_pos);

            if self
                .get_effective_props(fluid, neighbor_state_id)
                .is_some_and(|p| p.level == Level::L8 && p.falling == Falling::False)
            {
                source_count += 1;
            }
        }

        // Need at least 2 source neighbors
        if source_count < 2 {
            return false;
        }

        // Check the block below
        let below_pos = pos.down();
        let below_state = world.get_block_state(&below_pos);
        let below_state_id = below_state.id;

        // Check if block below is a stable source of the same fluid
        let below_is_same_source = self
            .get_effective_props(fluid, below_state_id)
            .is_some_and(|p| p.level == Level::L8 && p.falling == Falling::False);

        // Convert to source if below is solid or a source of same fluid
        below_is_same_source || below_state.is_solid_block()
    }

    /// Spreads fluid to a target position with the given state.
    ///
    /// Default implementation delegates to `apply_spread`. Implementations like
    /// lava can override to add fluid-specific logic (e.g., water -> stone conversion).
    fn spread_to(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        from_pos: &BlockPos,
        pos: &BlockPos,
        state_id: BlockStateId,
    ) {
        let new_props = FlowingFluidProperties::from_state_id(state_id, fluid);
        self.apply_spread(world, fluid, from_pos, pos, state_id, new_props);
    }

    /// Spreads fluid horizontally to adjacent positions using pathfinding.
    ///
    /// Uses `get_spread` to find optimal flow directions (shortest distance to holes)
    /// and the computed fluid state for each target position.
    fn flow_to_sides(
        &self,
        world: &Arc<World>,
        fluid: &Fluid,
        block_pos: &BlockPos,
        props: &FlowingFluidProperties,
    ) {
        let drop_off = self.get_level_decrease_per_block(world);
        let current_level = i32::from(props.level.to_index()) + 1;
        let effective_level = if props.falling == Falling::True {
            7
        } else {
            current_level - drop_off
        };

        if effective_level <= 0 {
            return;
        }

        let (spread_dirs, count) = pathfinder::get_spread(self, world, fluid, block_pos);

        for &(direction, state_id) in spread_dirs.iter().take(count) {
            let side_pos = block_pos.offset(direction.to_offset());

            self.spread_to(world, fluid, block_pos, &side_pos, state_id);
        }
    }
}
