use std::sync::Arc;
use std::sync::Mutex;

use crate::block::{
    GetComparatorOutputArgs, GetScreenHandlerFactoryArgs, OnPlaceArgs, OnSyncedBlockEventArgs,
    PlacedArgs,
};
use crate::block::{
    registry::BlockActionResult,
    {BlockBehaviour, NormalUseArgs},
};

use crate::block::entities::shulker_box::ShulkerBoxBlockEntity;
use rocketmc_data::BlockStateId;
use rocketmc_data::translation;
use rocketmc_inventory::Inventory;
use rocketmc_inventory::generic_container_screen_handler::create_generic_9x3;
use rocketmc_inventory::player::player_inventory::PlayerInventory;
use rocketmc_inventory::screen_handler::{
    InventoryPlayer, ScreenHandlerFactory, SharedScreenHandler,
};
use rocketmc_macros::rocketmc_block_from_tag;
use rocketmc_util::text::TextComponent;

struct ShulkerBoxScreenFactory(Arc<dyn Inventory>);

impl ScreenHandlerFactory for ShulkerBoxScreenFactory {
    fn create_screen_handler(
        &self,
        sync_id: u8,
        player_inventory: &Arc<PlayerInventory>,
        player: &dyn InventoryPlayer,
    ) -> Option<SharedScreenHandler> {
        let handler = create_generic_9x3(sync_id, player_inventory, self.0.clone(), player);
        let screen_handler_arc = Arc::new(Mutex::new(handler));

        Some(screen_handler_arc as SharedScreenHandler)
    }

    fn get_display_name(&self) -> TextComponent {
        rocketmc_macros::translate_cross!(
            translation::java::CONTAINER_SHULKERBOX,
            translation::bedrock::CONTAINER_SHULKERBOX
        )
    }
}

#[rocketmc_block_from_tag("minecraft:shulker_boxes")]
pub struct ShulkerBoxBlock;

type EndRodLikeProperties = rocketmc_data::block_properties::EndRodLikeProperties;

impl BlockBehaviour for ShulkerBoxBlock {
    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut props = EndRodLikeProperties::default(args.block);
        props.facing = args.direction.to_facing().opposite();
        props.to_state_id(args.block)
    }

    fn on_synced_block_event(&self, args: OnSyncedBlockEventArgs<'_>) -> bool {
        // On the server, we don't need the Animation steps for now, because the client is responsible for that.
        args.r#type == Self::OPEN_ANIMATION_EVENT_TYPE
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        {
            let barrel_block_entity = ShulkerBoxBlockEntity::new(*args.position);
            args.world.add_block_entity(Arc::new(barrel_block_entity));
        }
    }

    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        // Vanilla `ShulkerBoxBlock.canOpen`: the half block in front of the lid has to be free.
        // (The server does not track the lid animation, so this is checked on every opening.)
        {
            use rocketmc_data::FacingExt;
            let state_id = args.world.get_block_state_id(args.position);
            let facing = EndRodLikeProperties::from_state_id(state_id).facing;
            let step = facing.to_block_direction().to_offset();
            let pos = args.position;
            let (min_x, max_x) = match step.x {
                1 => (f64::from(pos.0.x) + 1.0, f64::from(pos.0.x) + 1.5),
                -1 => (f64::from(pos.0.x) - 0.5, f64::from(pos.0.x)),
                _ => (f64::from(pos.0.x), f64::from(pos.0.x) + 1.0),
            };
            let (min_y, max_y) = match step.y {
                1 => (f64::from(pos.0.y) + 1.0, f64::from(pos.0.y) + 1.5),
                -1 => (f64::from(pos.0.y) - 0.5, f64::from(pos.0.y)),
                _ => (f64::from(pos.0.y), f64::from(pos.0.y) + 1.0),
            };
            let (min_z, max_z) = match step.z {
                1 => (f64::from(pos.0.z) + 1.0, f64::from(pos.0.z) + 1.5),
                -1 => (f64::from(pos.0.z) - 0.5, f64::from(pos.0.z)),
                _ => (f64::from(pos.0.z), f64::from(pos.0.z) + 1.0),
            };
            let lid_space = rocketmc_util::math::boundingbox::BoundingBox::new(
                rocketmc_util::math::vector3::Vector3::new(min_x, min_y, min_z),
                rocketmc_util::math::vector3::Vector3::new(max_x, max_y, max_z),
            );
            if !args
                .world
                .is_space_empty(lid_space.expand(-1.0e-6, -1.0e-6, -1.0e-6))
            {
                return BlockActionResult::Success;
            }
        }

        if let Some(factory) = self.get_screen_handler_factory(GetScreenHandlerFactoryArgs {
            server: args.server,
            world: args.world,
            block: args.block,
            position: args.position,
            player: args.player,
        }) {
            args.player.increment_stat(
                rocketmc_data::statistic::StatisticCategory::Custom,
                rocketmc_data::statistic::CustomStatistic::OpenShulkerBox as i32,
                1,
            );
            args.player
                .open_handled_screen(factory.as_ref(), Some(*args.position));
        }

        BlockActionResult::Success
    }

    fn get_screen_handler_factory(
        &self,
        args: GetScreenHandlerFactoryArgs<'_>,
    ) -> Option<Box<dyn ScreenHandlerFactory>> {
        let block_entity = args.world.get_block_entity(args.position)?;

        // Unpack deferred structure loot on first open (non-spectators only),
        // like vanilla end-city shulker boxes.
        if args.player.gamemode.load() != rocketmc_util::GameMode::Spectator
            && let Some((loot_key, seed)) = block_entity.take_loot_table()
            && let Some(table) = crate::world::loot::get_loot_table(&loot_key)
            && let Some(inv) = block_entity.clone().get_inventory()
        {
            args.player
                .trigger_advancement(
                    crate::entity::player::advancement::trigger::AdvancementTrigger::PlayerGeneratesContainerLoot {
                        loot_table_id: loot_key.clone(),
                    },
                );
            crate::world::loot::fill_chest_inventory_handle(
                &inv,
                &table,
                seed,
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
            );
            inv.mark_dirty();
        }

        let inventory = block_entity.get_inventory()?;
        Some(Box::new(ShulkerBoxScreenFactory(inventory)))
    }

    fn get_comparator_output(&self, args: GetComparatorOutputArgs<'_>) -> Option<u8> {
        crate::block::container_comparator_output(&args)
    }
}

impl ShulkerBoxBlock {
    pub const OPEN_ANIMATION_EVENT_TYPE: u8 = 1;
}
