use rocketmc_data::block_properties::RespawnAnchorLikeProperties;
use rocketmc_data::item::Item;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::{BlockState, translation};
use rocketmc_macros::rocketmc_block;
use rocketmc_world::world::BlockFlags;

use crate::block::registry::BlockActionResult;
use crate::block::{
    BlockBehaviour, GetComparatorOutputArgs, NormalUseArgs, PathComputationType, UseWithItemArgs,
};
use crate::entity::EntityBase;

/// Vanilla `RespawnAnchorBlock.MAX_CHARGES`.
const MAX_CHARGES: u8 = 4;

#[rocketmc_block("minecraft:respawn_anchor")]
pub struct RespawnAnchorBlock;

impl BlockBehaviour for RespawnAnchorBlock {
    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        if args.item_stack.item.id != Item::GLOWSTONE.id {
            return BlockActionResult::PassToDefaultBlockAction;
        }

        let state_id = args.world.get_block_state_id(args.position);
        let mut props = RespawnAnchorLikeProperties::from_state_id(state_id);

        if props.charges >= MAX_CHARGES {
            return BlockActionResult::PassToDefaultBlockAction;
        }

        props.charges += 1;
        args.world.set_block_state(
            args.position,
            props.to_state_id(args.block),
            BlockFlags::NOTIFY_ALL,
        );
        args.world.emit_game_event(
            rocketmc_data::game_event::GameEvent::BlockChange.name(),
            args.position.to_centered_f64(),
        );

        args.item_stack
            .decrement_unless_creative(args.player.gamemode.load(), 1);

        args.world.play_sound(
            Sound::BlockRespawnAnchorCharge,
            SoundCategory::Blocks,
            &args.position.to_centered_f64(),
        );

        BlockActionResult::Success
    }

    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        let state_id = args.world.get_block_state_id(args.position);
        let props = RespawnAnchorLikeProperties::from_state_id(state_id);

        if props.charges == 0 {
            return BlockActionResult::Pass;
        }

        if !args.world.dimension.respawn_anchor_works {
            // Vanilla `removeBlock(pos, false)`: no break effects, no drops.
            args.world.set_block_state(
                args.position,
                rocketmc_data::Block::AIR.default_state.id,
                BlockFlags::NOTIFY_ALL,
            );
            args.world.explode_respawn_anchor(args.position);
            return BlockActionResult::SuccessServer;
        }

        let player = args.player;
        let world = args.world;
        let pos = *args.position;
        if player.set_respawn_point(
            world.dimension.clone(),
            pos,
            player.get_entity().yaw.load(),
            player.get_entity().pitch.load(),
            false,
        ) {
            world.play_sound(
                Sound::BlockRespawnAnchorSetSpawn,
                SoundCategory::Blocks,
                &pos.to_centered_f64(),
            );

            player.send_system_message(&rocketmc_macros::translate_cross!(
                translation::java::BLOCK_MINECRAFT_SET_SPAWN,
                translation::bedrock::TILE_BED_RESPAWNSET
            ));
            return BlockActionResult::SuccessServer;
        }

        BlockActionResult::Consume
    }

    /// Charges scale over the full signal range, so each charge is worth 15 / 4.
    /// Vanilla `RespawnAnchorBlock.getScaledChargeLevel`: `floor(charge / 4 * 15)`
    /// — 3/7/11/15, not the ceiling 4/8/12/15.
    fn get_comparator_output(&self, args: GetComparatorOutputArgs<'_>) -> Option<u8> {
        let props = RespawnAnchorLikeProperties::from_state_id(args.state.id);
        Some(props.charges * 15 / MAX_CHARGES)
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}
