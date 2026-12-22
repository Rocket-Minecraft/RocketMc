use std::sync::Arc;

use crate::block::blocks::redstone::block_receives_redstone_power;
use crate::block::registry::BlockActionResult;
use crate::block::{
    BlockBehaviour, ExplodeArgs, GetStateForNeighborUpdateArgs, NormalUseArgs,
    OnNeighborUpdateArgs, OnPlaceArgs, PathComputationType,
};
use crate::entity::EntityBase;
use crate::entity::player::Player;
use crate::world::World;
use rocketmc_data::block_properties::HorizontalFacing;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag;
use rocketmc_data::tag::Taggable;
use rocketmc_data::{Block, BlockState, BlockStateId};
use rocketmc_macros::rocketmc_block_from_tag;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::world::BlockFlags;

type FenceGateProperties = rocketmc_data::block_properties::OakFenceGateLikeProperties;

fn get_sound(block: &Block, open: bool) -> Sound {
    match (block, open) {
        (b, true) if b == &Block::BAMBOO_FENCE_GATE => Sound::BlockBambooWoodFenceGateOpen,
        (b, false) if b == &Block::BAMBOO_FENCE_GATE => Sound::BlockBambooWoodFenceGateClose,
        (b, true) if b == &Block::CHERRY_FENCE_GATE => Sound::BlockCherryWoodFenceGateOpen,
        (b, false) if b == &Block::CHERRY_FENCE_GATE => Sound::BlockCherryWoodFenceGateClose,
        (b, true) if b == &Block::CRIMSON_FENCE_GATE || b == &Block::WARPED_FENCE_GATE => {
            Sound::BlockNetherWoodFenceGateOpen
        }
        (b, false) if b == &Block::CRIMSON_FENCE_GATE || b == &Block::WARPED_FENCE_GATE => {
            Sound::BlockNetherWoodFenceGateClose
        }
        (_, true) => Sound::BlockFenceGateOpen,
        (_, false) => Sound::BlockFenceGateClose,
    }
}

pub fn toggle_fence_gate(
    world: &Arc<World>,
    block_pos: &BlockPos,
    player: &Player,
) -> BlockStateId {
    let (block, state) = world.get_block_and_state_id(block_pos);

    let mut fence_gate_props = FenceGateProperties::from_state_id(state);
    if fence_gate_props.open {
        fence_gate_props.open = false;
    } else {
        if fence_gate_props.facing
            == player
                .living_entity
                .entity
                .get_horizontal_facing()
                .opposite()
        {
            fence_gate_props.facing = player.get_entity().get_horizontal_facing();
        }
        fence_gate_props.open = true;
    }

    world.play_block_sound_expect(
        player,
        get_sound(block, fence_gate_props.open),
        SoundCategory::Blocks,
        *block_pos,
    );

    let game_event = if fence_gate_props.open {
        rocketmc_data::game_event::GameEvent::BlockOpen
    } else {
        rocketmc_data::game_event::GameEvent::BlockClose
    };
    world.emit_game_event(game_event.name(), block_pos.to_centered_f64());

    world.set_block_state(
        block_pos,
        fence_gate_props.to_state_id(block),
        BlockFlags::NOTIFY_LISTENERS,
    );
    fence_gate_props.to_state_id(block)
}

/// Player-less fence-gate toggle for wind-charge bursts (vanilla
/// `FenceGateBlock.onExplosionHit` → `setOpen(null, ...)`): the facing is
/// kept, only the open state flips.
fn toggle_fence_gate_by_explosion(world: &Arc<World>, block_pos: &BlockPos) {
    let (block, state) = world.get_block_and_state_id(block_pos);

    let mut fence_gate_props = FenceGateProperties::from_state_id(state);
    fence_gate_props.open = !fence_gate_props.open;

    world.play_block_sound(
        get_sound(block, fence_gate_props.open),
        SoundCategory::Blocks,
        *block_pos,
    );

    let game_event = if fence_gate_props.open {
        rocketmc_data::game_event::GameEvent::BlockOpen
    } else {
        rocketmc_data::game_event::GameEvent::BlockClose
    };
    world.emit_game_event(game_event.name(), block_pos.to_centered_f64());

    world.set_block_state(
        block_pos,
        fence_gate_props.to_state_id(block),
        BlockFlags::NOTIFY_LISTENERS,
    );
}

#[rocketmc_block_from_tag("minecraft:fence_gates")]
pub struct FenceGateBlock;

impl BlockBehaviour for FenceGateBlock {
    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut fence_gate_props = FenceGateProperties::default(args.block);
        // Vanilla `FenceGateBlock.getStateForPlacement`: the gate faces the
        // player, i.e. the opposite of the player's look direction.
        fence_gate_props.facing = args.player.get_entity().get_horizontal_facing().opposite();

        let powered = block_receives_redstone_power(args.world, args.position);
        fence_gate_props.powered = powered;
        fence_gate_props.open = powered;
        fence_gate_props.in_wall = is_in_wall(args.world, args.position, fence_gate_props.facing);

        fence_gate_props.to_state_id(args.block)
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        let mut fence_props = FenceGateProperties::from_state_id(args.state_id);
        let side_offset_left = args
            .position
            .offset(fence_props.facing.rotate_clockwise().to_offset());
        let side_offset_right = args
            .position
            .offset(fence_props.facing.rotate_counter_clockwise().to_offset());
        if args.neighbor_position == &side_offset_left
            || args.neighbor_position == &side_offset_right
        {
            fence_props.in_wall = is_in_wall(args.world, args.position, fence_props.facing);
        }
        fence_props.to_state_id(args.block)
    }

    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        {
            toggle_fence_gate(args.world, args.position, args.player);

            BlockActionResult::Success
        }
    }

    fn on_neighbor_update(&self, args: OnNeighborUpdateArgs<'_>) {
        {
            let block_state = args.world.get_block_state(args.position);
            let mut fence_gate_props = FenceGateProperties::from_state_id(block_state.id);
            let powered = block_receives_redstone_power(args.world, args.position);

            if powered == fence_gate_props.powered {
                return;
            }

            fence_gate_props.powered = powered;

            if powered != fence_gate_props.open {
                fence_gate_props.open = powered;

                args.world.play_block_sound(
                    get_sound(args.block, powered),
                    SoundCategory::Blocks,
                    *args.position,
                );
                let game_event = if powered {
                    rocketmc_data::game_event::GameEvent::BlockOpen
                } else {
                    rocketmc_data::game_event::GameEvent::BlockClose
                };
                args.world
                    .emit_game_event(game_event.name(), args.position.to_centered_f64());
            }

            args.world.set_block_state(
                args.position,
                fence_gate_props.to_state_id(args.block),
                BlockFlags::NOTIFY_LISTENERS,
            );
        }
    }

    fn is_pathfindable(&self, state: &BlockState, computation_type: PathComputationType) -> bool {
        match computation_type {
            PathComputationType::Land | PathComputationType::Air => {
                FenceGateProperties::from_state_id(state.id).open
            }
            PathComputationType::Water => false,
        }
    }

    fn explode(&self, args: ExplodeArgs<'_>) {
        // Vanilla `FenceGateBlock.onExplosionHit`: a wind-charge burst toggles
        // the fence gate open/closed.
        toggle_fence_gate_by_explosion(args.world, args.position);
    }
}

fn is_in_wall(world: &World, pos: &BlockPos, facing: HorizontalFacing) -> bool {
    let side_offset_left = pos.offset(facing.rotate_clockwise().to_offset());
    let side_offset_right = pos.offset(facing.rotate_counter_clockwise().to_offset());

    world
        .get_block(&side_offset_left)
        .has_tag(&tag::Block::MINECRAFT_WALLS)
        || world
            .get_block(&side_offset_right)
            .has_tag(&tag::Block::MINECRAFT_WALLS)
}
