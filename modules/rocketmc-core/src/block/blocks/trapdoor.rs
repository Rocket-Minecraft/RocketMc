use crate::block::blocks::redstone::block_receives_redstone_power;
use crate::block::registry::BlockActionResult;
use crate::block::{
    BlockBehaviour, ExplodeArgs, GetStateForNeighborUpdateArgs, NormalUseArgs,
    OnNeighborUpdateArgs, OnPlaceArgs, PathComputationType,
};
use crate::entity::EntityBase;
use crate::entity::player::Player;
use crate::world::World;
use rocketmc_data::BlockDirection;
use rocketmc_data::block_properties::Half;
use rocketmc_data::fluid::Fluid;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::Taggable;
use rocketmc_data::{Block, BlockState, BlockStateId, tag};
use rocketmc_macros::rocketmc_block_from_tag;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockFlags;
use std::sync::Arc;

type TrapDoorProperties = rocketmc_data::block_properties::OakTrapdoorLikeProperties;

fn toggle_trapdoor(player: &Player, world: &Arc<World>, block_pos: &BlockPos) {
    let (block, block_state) = world.get_block_and_state_id(block_pos);
    let mut trapdoor_props = TrapDoorProperties::from_state_id(block_state);
    trapdoor_props.open = !trapdoor_props.open;

    world.play_block_sound_expect(
        player,
        get_sound(block, trapdoor_props.open),
        SoundCategory::Blocks,
        *block_pos,
    );

    let game_event = if trapdoor_props.open {
        rocketmc_data::game_event::GameEvent::BlockOpen
    } else {
        rocketmc_data::game_event::GameEvent::BlockClose
    };
    world.emit_game_event(game_event.name(), block_pos.to_centered_f64());

    world.set_block_state(
        block_pos,
        trapdoor_props.to_state_id(block),
        BlockFlags::NOTIFY_LISTENERS,
    );
}

/// Player-less trapdoor toggle used by wind-charge bursts (vanilla
/// `TrapDoorBlock.onExplosionHit` → `setOpen(null, ...)`); iron trapdoors
/// are toggled too, like any other.
fn toggle_trapdoor_by_explosion(world: &Arc<World>, block_pos: &BlockPos) {
    let (block, block_state) = world.get_block_and_state_id(block_pos);
    let mut trapdoor_props = TrapDoorProperties::from_state_id(block_state);
    trapdoor_props.open = !trapdoor_props.open;

    world.play_block_sound(
        get_sound(block, trapdoor_props.open),
        SoundCategory::Blocks,
        *block_pos,
    );

    let game_event = if trapdoor_props.open {
        rocketmc_data::game_event::GameEvent::BlockOpen
    } else {
        rocketmc_data::game_event::GameEvent::BlockClose
    };
    world.emit_game_event(game_event.name(), block_pos.to_centered_f64());

    world.set_block_state(
        block_pos,
        trapdoor_props.to_state_id(block),
        BlockFlags::NOTIFY_LISTENERS,
    );
}

fn can_open_trapdoor(block: &Block) -> bool {
    if block == &Block::IRON_TRAPDOOR {
        return false;
    }
    true
}

fn get_sound(block: &Block, open: bool) -> Sound {
    if block.has_tag(&tag::Block::MINECRAFT_WOODEN_TRAPDOORS) {
        use crate::block::blocks::doors::{WoodKind, wood_kind};
        return match (wood_kind(block), open) {
            (WoodKind::Wood, true) => Sound::BlockWoodenTrapdoorOpen,
            (WoodKind::Wood, false) => Sound::BlockWoodenTrapdoorClose,
            (WoodKind::Cherry, true) => Sound::BlockCherryWoodTrapdoorOpen,
            (WoodKind::Cherry, false) => Sound::BlockCherryWoodTrapdoorClose,
            (WoodKind::Bamboo, true) => Sound::BlockBambooWoodTrapdoorOpen,
            (WoodKind::Bamboo, false) => Sound::BlockBambooWoodTrapdoorClose,
            (WoodKind::Nether, true) => Sound::BlockNetherWoodTrapdoorOpen,
            (WoodKind::Nether, false) => Sound::BlockNetherWoodTrapdoorClose,
        };
    }
    if open {
        if block.has_tag(&tag::Block::MINECRAFT_WOODEN_TRAPDOORS) {
            Sound::BlockWoodenTrapdoorOpen
        } else if block == &Block::IRON_TRAPDOOR {
            Sound::BlockIronTrapdoorOpen
        } else {
            Sound::BlockCopperTrapdoorOpen
        }
    } else if block.has_tag(&tag::Block::MINECRAFT_WOODEN_TRAPDOORS) {
        Sound::BlockWoodenTrapdoorClose
    } else if block == &Block::IRON_TRAPDOOR {
        Sound::BlockIronTrapdoorClose
    } else {
        Sound::BlockCopperTrapdoorClose
    }
}

#[rocketmc_block_from_tag("minecraft:trapdoors")]
pub struct TrapDoorBlock;

impl BlockBehaviour for TrapDoorBlock {
    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        {
            if !can_open_trapdoor(args.block) {
                return BlockActionResult::Pass;
            }

            toggle_trapdoor(args.player, args.world, args.position);

            BlockActionResult::Success
        }
    }

    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut trapdoor_props = TrapDoorProperties::default(args.block);
        trapdoor_props.waterlogged = args.replacing.water_source();

        let powered = block_receives_redstone_power(args.world, args.position);

        // Vanilla `TrapDoorBlock.getStateForPlacement`: FACING is always the
        // opposite of the player's look direction, no matter which face was
        // clicked (floor, ceiling or side).
        trapdoor_props.facing = args.player.get_entity().get_horizontal_facing().opposite();

        trapdoor_props.half = match args.direction {
            BlockDirection::Up => Half::Top,
            BlockDirection::Down => Half::Bottom,
            _ => {
                if args.use_item_on.cursor_pos.y > 0.5 {
                    Half::Top
                } else {
                    Half::Bottom
                }
            }
        };

        trapdoor_props.powered = powered;
        trapdoor_props.open = powered;

        trapdoor_props.to_state_id(args.block)
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        let trapdoor_props = TrapDoorProperties::from_state_id(args.state_id);
        if trapdoor_props.waterlogged {
            args.world.schedule_fluid_tick(
                &Fluid::WATER,
                *args.position,
                Fluid::WATER.flow_speed as u16,
                TickPriority::Normal,
            );
        }
        args.state_id
    }

    fn on_neighbor_update(&self, args: OnNeighborUpdateArgs<'_>) {
        let block_state = args.world.get_block_state(args.position);
        let mut trapdoor_props = TrapDoorProperties::from_state_id(block_state.id);
        let powered = block_receives_redstone_power(args.world, args.position);

        if powered != trapdoor_props.powered {
            if powered != trapdoor_props.open {
                trapdoor_props.open = powered;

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

            trapdoor_props.powered = powered;

            args.world.set_block_state(
                args.position,
                trapdoor_props.to_state_id(args.block),
                BlockFlags::NOTIFY_LISTENERS,
            );
        }
    }

    fn is_pathfindable(&self, state: &BlockState, computation_type: PathComputationType) -> bool {
        let props = TrapDoorProperties::from_state_id(state.id);
        match computation_type {
            PathComputationType::Land | PathComputationType::Air => props.open,
            PathComputationType::Water => props.waterlogged,
        }
    }

    fn explode(&self, args: ExplodeArgs<'_>) {
        // Vanilla `TrapDoorBlock.onExplosionHit`: a wind-charge burst toggles
        // the trapdoor, iron trapdoors included.
        toggle_trapdoor_by_explosion(args.world, args.position);
    }
}
