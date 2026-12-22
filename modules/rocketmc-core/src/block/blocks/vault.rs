use std::sync::Arc;

use rocketmc_data::BlockStateId;
use rocketmc_data::block_properties::{LadderLikeProperties, VaultLikeProperties, VaultState};
use rocketmc_data::item::Item;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_macros::rocketmc_block;
use rocketmc_world::world::BlockFlags;

use crate::block::entities::vault::VaultBlockEntity;
use crate::block::registry::BlockActionResult;
use crate::block::{BlockBehaviour, OnPlaceArgs, PlacedArgs, UseWithItemArgs};

#[rocketmc_block("minecraft:vault")]
pub struct VaultBlock;

impl BlockBehaviour for VaultBlock {
    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut props = LadderLikeProperties::default(args.block);
        props.facing = args
            .player
            .living_entity
            .entity
            .get_horizontal_facing()
            .opposite();
        props.to_state_id(args.block)
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        let entity = VaultBlockEntity::new(*args.position);
        args.world.add_block_entity(Arc::new(entity));
    }

    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        if args.item_stack.is_empty() {
            return BlockActionResult::PassToDefaultBlockAction;
        }
        let state_id = args.world.get_block_state_id(args.position);
        let mut props = VaultLikeProperties::from_state_id(state_id);
        if props.vault_state != VaultState::Active {
            return BlockActionResult::PassToDefaultBlockAction;
        }

        let Some(block_entity) = args.world.get_block_entity(args.position) else {
            return BlockActionResult::PassToDefaultBlockAction;
        };
        let Some(vault_entity) = block_entity.as_any().downcast_ref::<VaultBlockEntity>() else {
            return BlockActionResult::PassToDefaultBlockAction;
        };

        let item_id = args.item_stack.item.id;
        let is_valid_key = if props.ominous {
            item_id == Item::OMINOUS_TRIAL_KEY.id
        } else {
            item_id == Item::TRIAL_KEY.id
        };

        if !is_valid_key {
            args.world.play_sound(
                Sound::BlockVaultInsertItemFail,
                SoundCategory::Blocks,
                &args.position.to_f64(),
            );
            return BlockActionResult::SuccessServer;
        }

        let player_uuid = args.player.gameprofile.id;

        if vault_entity.has_rewarded(&player_uuid) {
            args.world.play_sound(
                Sound::BlockVaultRejectRewardedPlayer,
                SoundCategory::Blocks,
                &args.position.to_f64(),
            );
            return BlockActionResult::SuccessServer;
        }

        // Roll the vault's configured loot table (normal / ominous reward)
        // instead of a fixed emerald/diamond/iron drop — vanilla vaults hand
        // out the whole `chests/trial_chambers/reward[_ominous]` pool with
        // enchanted books, armor and tools.
        let loot_key = if props.ominous {
            "minecraft:chests/trial_chambers/reward_ominous"
        } else {
            "minecraft:chests/trial_chambers/reward"
        };
        let loot_stacks =
            crate::world::loot::get_loot_table(loot_key).map_or_else(Vec::new, |table| {
                table.generate_loot_with_context(
                    rand::random::<u64>() as i64,
                    &crate::world::loot::LootContextParameters {
                        world: Some(args.world),
                        position: Some(args.position.to_f64()),
                        this_entity: Some(args.player.as_ref()),
                        luck: args
                            .player
                            .living_entity
                            .get_attribute_value(&rocketmc_data::attributes::Attributes::LUCK)
                            as f32,
                        ..Default::default()
                    },
                )
            });

        if let Some(server) = args.world.server.upgrade() {
            let mut event =
                crate::plugin::api::events::block::block_dispense_loot::BlockDispenseLootEvent::new(
                    *args.position,
                    args.world.clone(),
                    loot_stacks.clone(),
                );
            server.plugin_manager.fire_blocking(&server, &mut event);
            if event.cancelled {
                // The key is kept and the player can try again.
                return BlockActionResult::SuccessServer;
            }
        }

        vault_entity.mark_rewarded(player_uuid);

        args.item_stack
            .decrement_unless_creative(args.player.gamemode.load(), 1);

        args.world.play_sound(
            Sound::BlockVaultInsertItem,
            SoundCategory::Blocks,
            &args.position.to_f64(),
        );
        args.world.play_sound(
            Sound::BlockVaultOpenShutter,
            SoundCategory::Blocks,
            &args.position.to_f64(),
        );

        // Vanilla: the shutter opens (`Unlocking`, 20 ticks), then the vault ejects one reward
        // every 20 ticks (`Ejecting`) and finally closes again. `VaultBlockEntity::tick` drives it.
        props.vault_state = VaultState::Unlocking;
        args.world.set_block_state(
            args.position,
            props.to_state_id(args.block),
            BlockFlags::NOTIFY_ALL,
        );

        vault_entity.start_unlocking(loot_stacks);

        BlockActionResult::SuccessServer
    }
}
