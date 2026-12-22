use crate::block::BlockIsReplacing;
use crate::block::CanPlaceAtArgs;
use crate::block::EmitsRedstonePowerArgs;
use crate::block::GetRedstonePowerArgs;
use crate::block::GetStateForNeighborUpdateArgs;
use crate::block::OnNeighborUpdateArgs;
use crate::block::OnPlaceArgs;
use crate::block::OnScheduledTickArgs;
use crate::block::OnStateReplacedArgs;
use crate::block::PlacedArgs;
use crate::entity::EntityBase;
use rocketmc_data::Block;
use rocketmc_data::BlockDirection;
use rocketmc_data::BlockId;
use rocketmc_data::BlockStateId;
use rocketmc_data::FacingExt;
use rocketmc_data::HorizontalFacingExt;
use rocketmc_data::block_properties::Facing;
use rocketmc_data::world::WorldEvent;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockAccessor;
use rocketmc_world::world::BlockFlags;
use std::sync::Arc;

pub const RECENT_TOGGLE_TIMER: u64 = 60;
pub const MAX_RECENT_TOGGLES: usize = 8;
pub const RESTART_DELAY: u16 = 160;
pub const TOGGLE_DELAY: u16 = 2;

/// Vanilla `RedstoneTorchBlock.tick` starts by dropping toggles older than
/// `RECENT_TOGGLE_TIMER` from the head of the level's list (entries are
/// appended in game-time order, so this is a global age filter).
fn prune_old_toggles(history: &mut Vec<(BlockPos, u64)>, game_time: u64) {
    history.retain(|&(_, when)| game_time.saturating_sub(when) <= RECENT_TOGGLE_TIMER);
}

/// Vanilla `RedstoneTorchBlock.isToggledTooFrequently`: appends the toggle
/// when `add`, then counts entries at `pos`; 8 or more within the window
/// means burnout.
fn toggled_too_frequently(
    history: &mut Vec<(BlockPos, u64)>,
    game_time: u64,
    pos: BlockPos,
    add: bool,
) -> bool {
    if add {
        history.push((pos, game_time));
    }
    history.iter().filter(|&&(p, _)| p == pos).count() >= MAX_RECENT_TOGGLES
}

type RWallTorchProps = rocketmc_data::block_properties::FurnaceLikeProperties;
type RTorchProps = rocketmc_data::block_properties::RedstoneOreLikeProperties;

use crate::block::{BlockBehaviour, BlockMetadata};
use crate::world::World;

use super::block_receives_redstone_power;
use super::get_redstone_power;

pub struct RedstoneTorchBlock;

impl BlockMetadata for RedstoneTorchBlock {
    fn ids() -> Box<[BlockId]> {
        [BlockId::REDSTONE_TORCH, BlockId::REDSTONE_WALL_TORCH].into()
    }
}

impl BlockBehaviour for RedstoneTorchBlock {
    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let world = args.world;
        let block = args.block;
        let location = args.position;

        if args.direction == BlockDirection::Down {
            let support_block = world.get_block_state(&location.down());
            if support_block.is_center_solid(BlockDirection::Up) {
                return block.default_state.id;
            }
        }
        let mut directions = args.player.get_entity().get_entity_facing_order();

        if args.replacing == BlockIsReplacing::None {
            let face = args.direction.to_facing();
            let mut i = 0;
            while i < directions.len() && directions[i] != face {
                i += 1;
            }

            if i > 0 {
                directions.copy_within(0..i, 1);
                directions[0] = face;
            }
        } else if directions[0] == Facing::Down {
            let support_block = world.get_block_state(&location.down());
            if support_block.is_center_solid(BlockDirection::Up) {
                return block.default_state.id;
            }
        }

        for dir in directions {
            if dir != Facing::Up
                && dir != Facing::Down
                && can_place_at(world, location, dir.to_block_direction())
            {
                let mut torch_props = RWallTorchProps::default(&Block::REDSTONE_WALL_TORCH);
                if let Some(facing) = dir.opposite().to_horizontal_facing() {
                    torch_props.facing = facing;
                    return torch_props.to_state_id(&Block::REDSTONE_WALL_TORCH);
                }
            }
        }

        let support_block = world.get_block_state(&location.down());
        if support_block.is_center_solid(BlockDirection::Up) {
            block.default_state.id
        } else {
            BlockStateId::AIR
        }
    }

    fn can_place_at(&self, args: CanPlaceAtArgs<'_>) -> bool {
        let support_block = args.block_accessor.get_block_state(&args.position.down());
        if support_block.is_center_solid(BlockDirection::Up) {
            return true;
        }
        for dir in BlockDirection::horizontal() {
            if can_place_at(args.block_accessor, args.position, dir.to_block_direction()) {
                return true;
            }
        }
        false
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        if args.block == &Block::REDSTONE_WALL_TORCH {
            let props = RWallTorchProps::from_state_id(args.state_id);
            if props.facing.to_block_direction().opposite() == args.direction
                && !can_place_at(
                    args.world,
                    args.position,
                    props.facing.to_block_direction().opposite(),
                )
            {
                return BlockStateId::AIR;
            }
        } else if args.direction == BlockDirection::Down {
            let support_block = args.world.get_block_state(&args.position.down());
            if !support_block.is_center_solid(BlockDirection::Up) {
                return BlockStateId::AIR;
            }
        }
        args.state_id
    }

    fn on_neighbor_update(&self, args: OnNeighborUpdateArgs<'_>) {
        {
            let state = args.world.get_block_state(args.position);

            if args
                .world
                .is_block_tick_scheduled(args.position, args.block)
            {
                return;
            }

            if args.block == &Block::REDSTONE_WALL_TORCH {
                let props = RWallTorchProps::from_state_id(state.id);
                if props.lit
                    != should_be_lit(
                        args.world,
                        args.position,
                        props.facing.to_block_direction().opposite(),
                    )
                {
                    args.world.schedule_block_tick(
                        args.block,
                        *args.position,
                        TOGGLE_DELAY,
                        TickPriority::Normal,
                    );
                }
            } else if args.block == &Block::REDSTONE_TORCH {
                let props = RTorchProps::from_state_id(state.id);
                if props.lit != should_be_lit(args.world, args.position, BlockDirection::Down) {
                    args.world.schedule_block_tick(
                        args.block,
                        *args.position,
                        TOGGLE_DELAY,
                        TickPriority::Normal,
                    );
                }
            }
        }
    }

    fn emits_redstone_power(&self, _args: EmitsRedstonePowerArgs<'_>) -> bool {
        true
    }

    fn get_weak_redstone_power(&self, args: GetRedstonePowerArgs<'_>) -> u8 {
        if args.block == &Block::REDSTONE_WALL_TORCH {
            let props = RWallTorchProps::from_state_id(args.state.id);
            if props.lit && args.direction != props.facing.to_block_direction() {
                return 15;
            }
        } else if args.block == &Block::REDSTONE_TORCH {
            let props = RTorchProps::from_state_id(args.state.id);
            if props.lit && args.direction != BlockDirection::Up {
                return 15;
            }
        }
        0
    }

    fn get_strong_redstone_power(&self, args: GetRedstonePowerArgs<'_>) -> u8 {
        if args.direction == BlockDirection::Down {
            if args.block == &Block::REDSTONE_WALL_TORCH {
                let props = RWallTorchProps::from_state_id(args.state.id);
                if props.lit {
                    return 15;
                }
            } else if args.block == &Block::REDSTONE_TORCH {
                let props = RTorchProps::from_state_id(args.state.id);
                if props.lit {
                    return 15;
                }
            }
        }
        0
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        // Vanilla `RedstoneTorchBlock.tick` expires old toggles before
        // consulting the burnout state.
        let game_time = args.world.get_world_age() as u64;
        {
            let mut history = args
                .world
                .redstone_torch_toggles
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            prune_old_toggles(&mut history, game_time)
        };

        let (block, state) = args.world.get_block_and_state(args.position);
        if block == &Block::REDSTONE_WALL_TORCH {
            let mut props = RWallTorchProps::from_state_id(state.id);
            let should_be_lit_now = should_be_lit(
                args.world,
                args.position,
                props.facing.to_block_direction().opposite(),
            );
            if props.lit {
                if !should_be_lit_now {
                    props.lit = false;
                    args.world.set_block_state(
                        args.position,
                        props.to_state_id(block),
                        BlockFlags::NOTIFY_ALL,
                    );
                    update_neighbors(args.world, args.position);
                    let burned_out = {
                        let mut history = args
                            .world
                            .redstone_torch_toggles
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        toggled_too_frequently(&mut history, game_time, *args.position, true)
                    };
                    if burned_out {
                        args.world.sync_world_event(
                            WorldEvent::RedstoneTorchBurnout,
                            *args.position,
                            0,
                        );
                        args.world.schedule_block_tick(
                            block,
                            *args.position,
                            RESTART_DELAY,
                            TickPriority::Normal,
                        );
                    }
                }
            } else if should_be_lit_now
                && !{
                    let mut history = args
                        .world
                        .redstone_torch_toggles
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    toggled_too_frequently(&mut history, game_time, *args.position, false)
                }
            {
                props.lit = true;
                args.world.set_block_state(
                    args.position,
                    props.to_state_id(block),
                    BlockFlags::NOTIFY_ALL,
                );
                update_neighbors(args.world, args.position);
            }
        } else if block == &Block::REDSTONE_TORCH {
            let mut props = RTorchProps::from_state_id(state.id);
            let should_be_lit_now = should_be_lit(args.world, args.position, BlockDirection::Down);
            if props.lit {
                if !should_be_lit_now {
                    props.lit = false;
                    args.world.set_block_state(
                        args.position,
                        props.to_state_id(block),
                        BlockFlags::NOTIFY_ALL,
                    );
                    update_neighbors(args.world, args.position);
                    let burned_out = {
                        let mut history = args
                            .world
                            .redstone_torch_toggles
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        toggled_too_frequently(&mut history, game_time, *args.position, true)
                    };
                    if burned_out {
                        args.world.sync_world_event(
                            WorldEvent::RedstoneTorchBurnout,
                            *args.position,
                            0,
                        );
                        args.world.schedule_block_tick(
                            block,
                            *args.position,
                            RESTART_DELAY,
                            TickPriority::Normal,
                        );
                    }
                }
            } else if should_be_lit_now
                && !{
                    let mut history = args
                        .world
                        .redstone_torch_toggles
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    toggled_too_frequently(&mut history, game_time, *args.position, false)
                }
            {
                props.lit = true;
                args.world.set_block_state(
                    args.position,
                    props.to_state_id(block),
                    BlockFlags::NOTIFY_ALL,
                );
                update_neighbors(args.world, args.position);
            }
        }
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        update_neighbors(args.world, args.position);
    }

    fn on_state_replaced(&self, args: OnStateReplacedArgs<'_>) {
        // Vanilla `affectNeighborsAfterRemoval` only notifies neighbours; the
        // toggle history is never cleared, so a torch replaced within 60
        // ticks inherits the previous one's burnout progress.
        if !args.moved {
            update_neighbors(args.world, args.position);
        }
    }
}

pub fn should_be_lit(world: &World, pos: &BlockPos, face: BlockDirection) -> bool {
    let other_pos = pos.offset(face.to_offset());
    let (block, state) = world.get_block_and_state(&other_pos);
    // Vanilla `RedstoneTorchBlock.hasNeighborSignal` checks
    // `world.hasSignal(support, facing)`: the torch goes out when its support block
    // emits power itself (e.g. a redstone block), is strongly powered, or receives
    // (weak) power from any neighbour — notably redstone dust placed on top of the
    // support block, which is the classic NOT gate.
    get_redstone_power(block, state, world, &other_pos, face) == 0
        && !block_receives_redstone_power(world, &other_pos)
}

pub fn update_neighbors(world: &Arc<World>, pos: &BlockPos) {
    for dir in BlockDirection::all() {
        let other_pos = pos.offset(dir.to_offset());
        world.update_neighbors(&other_pos, None);
    }
}

fn can_place_at(world: &dyn BlockAccessor, block_pos: &BlockPos, facing: BlockDirection) -> bool {
    world
        .get_block_state(&block_pos.offset(facing.to_offset()))
        .is_side_solid(facing.opposite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torch_burnout_requires_eight_toggles_in_sixty_ticks() {
        let pos = BlockPos::new(10, 64, 10);
        let mut history = Vec::new();

        for tick in 1..=7 {
            assert!(
                !toggled_too_frequently(&mut history, tick, pos, true),
                "toggle {tick} should not cause burnout"
            );
        }

        assert!(
            toggled_too_frequently(&mut history, 8, pos, true),
            "8th toggle within 60 ticks must cause burnout"
        );

        assert!(
            toggled_too_frequently(&mut history, 10, pos, false),
            "must remain burned out while toggles are recent"
        );

        prune_old_toggles(&mut history, 80);
        assert!(
            !toggled_too_frequently(&mut history, 80, pos, false),
            "toggles older than 60 ticks must expire"
        );
    }

    #[test]
    fn torch_history_counts_only_the_matching_position() {
        let pos = BlockPos::new(10, 64, 10);
        let other = BlockPos::new(11, 64, 10);
        let mut history = Vec::new();

        for tick in 1..=7 {
            history.push((other, tick));
        }
        assert!(
            !toggled_too_frequently(&mut history, 8, pos, true),
            "toggles at another position must not count"
        );
    }
}
