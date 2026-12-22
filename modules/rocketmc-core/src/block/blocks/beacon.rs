use std::sync::Arc;
use std::sync::Mutex;

use rocketmc_data::translation;
use rocketmc_inventory::Inventory;
use rocketmc_inventory::beacon_screen_handler::create_beacon_handler;
use rocketmc_inventory::player::player_inventory::PlayerInventory;
use rocketmc_inventory::screen_handler::{
    InventoryPlayer, ScreenHandlerFactory, SharedScreenHandler,
};
use rocketmc_macros::rocketmc_block;
use rocketmc_util::text::TextComponent;

use crate::block::registry::BlockActionResult;
use crate::block::{BlockBehaviour, GetScreenHandlerFactoryArgs, NormalUseArgs};

// Create the factory just like ChestScreenFactory
struct BeaconScreenFactory(
    Arc<dyn Inventory>,
    Arc<dyn crate::block::entities::PropertyDelegate>,
);

impl ScreenHandlerFactory for BeaconScreenFactory {
    fn create_screen_handler(
        &self,
        sync_id: u8,
        player_inventory: &Arc<PlayerInventory>,
        _player: &dyn InventoryPlayer,
    ) -> Option<SharedScreenHandler> {
        let concrete_handler =
            create_beacon_handler(sync_id, player_inventory, self.0.clone(), &self.1);
        let concrete_arc = Arc::new(Mutex::new(concrete_handler));

        Some(concrete_arc as SharedScreenHandler)
    }

    fn get_display_name(&self) -> TextComponent {
        rocketmc_macros::translate_cross!(
            translation::java::CONTAINER_BEACON,
            translation::bedrock::CONTAINER_BEACON
        )
    }
}

#[rocketmc_block("minecraft:beacon")]
pub struct BeaconBlock;

impl BlockBehaviour for BeaconBlock {
    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        self.get_screen_handler_factory(GetScreenHandlerFactoryArgs {
            server: args.server,
            world: args.world,
            block: args.block,
            position: args.position,
            player: args.player,
        })
        .map_or(BlockActionResult::Fail, |factory| {
            args.player.increment_stat(
                rocketmc_data::statistic::StatisticCategory::Custom,
                rocketmc_data::statistic::CustomStatistic::InteractWithBeacon as i32,
                1,
            );

            // Open the screen using the factory
            args.player
                .open_handled_screen(factory.as_ref(), Some(*args.position));

            BlockActionResult::Success
        })
    }

    fn get_screen_handler_factory(
        &self,
        args: GetScreenHandlerFactoryArgs<'_>,
    ) -> Option<Box<dyn ScreenHandlerFactory>> {
        let block_entity = args.world.get_block_entity(args.position)?;
        let inventory = block_entity.clone().get_inventory()?;
        let property_delegate = block_entity.to_property_delegate()?;
        Some(Box::new(BeaconScreenFactory(inventory, property_delegate)))
    }
}
