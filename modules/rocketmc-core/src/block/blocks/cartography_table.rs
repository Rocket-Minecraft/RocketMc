use crate::block::registry::BlockActionResult;
use crate::block::{BlockBehaviour, GetScreenHandlerFactoryArgs, NormalUseArgs};

use rocketmc_data::data_component::DataComponent;
use rocketmc_data::data_component_impl::{MapIdImpl, MapPostProcessing};
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::translation;
use rocketmc_inventory::cartography_table_screen_handler::{
    CartographyMapInfo, CartographyTableScreenHandler, MapInfoLookup, MapResultPostProcess,
};
use rocketmc_inventory::player::player_inventory::PlayerInventory;
use rocketmc_inventory::screen_handler::{
    InventoryPlayer, ScreenHandlerFactory, SharedScreenHandler,
};
use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::text::TextComponent;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};

#[rocketmc_block("minecraft:cartography_table")]
pub struct CartographyTableBlock;

impl BlockBehaviour for CartographyTableBlock {
    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        if let Some(factory) = self.get_screen_handler_factory(GetScreenHandlerFactoryArgs {
            server: args.server,
            world: args.world,
            block: args.block,
            position: args.position,
            player: args.player,
        }) {
            args.player.increment_stat(
                rocketmc_data::statistic::StatisticCategory::Custom,
                rocketmc_data::statistic::CustomStatistic::InteractWithCartographyTable as i32,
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
        // Vanilla `CartographyTableMenu`'s `ContainerLevelAccess`: the world
        // the table lives in, used to read and create map data like vanilla's
        // `MapItemSavedData`.
        Some(Box::new(CartographyTableScreenFactory {
            world: Some(Arc::clone(args.world)),
            position: Some(*args.position),
        }))
    }
}

struct CartographyTableScreenFactory {
    world: Option<Arc<crate::world::World>>,
    position: Option<BlockPos>,
}

impl ScreenHandlerFactory for CartographyTableScreenFactory {
    fn create_screen_handler(
        &self,
        sync_id: u8,
        player_inventory: &Arc<PlayerInventory>,
        _player: &dyn InventoryPlayer,
    ) -> Option<SharedScreenHandler> {
        // The inventory crate cannot reach `rocketmc-core`'s world, so the two
        // level-dependent pieces are injected as callbacks from here:
        // `MapItem.getSavedData` (locked/scale conditions) and
        // `MapItem.onCraftedPostProcess` (scale/lock on the taken result).
        let map_info: Option<MapInfoLookup> = self.world.clone().map(|world| {
            Arc::new(move |stack: &ItemStack| map_saved_data_info(&world, stack)) as MapInfoLookup
        });
        let post_process: Option<MapResultPostProcess> = self.world.clone().map(|world| {
            let position = self.position.unwrap_or(BlockPos::ZERO);
            // Vanilla `lastSoundTime`: the take-result sound plays once per
            // game-time tick.
            let last_sound_time = AtomicI64::new(-1);
            Arc::new(move |stack: &mut ItemStack| {
                map_on_crafted_post_process(&world, stack);
                let game_time = world.get_world_age();
                if last_sound_time.swap(game_time, Ordering::SeqCst) != game_time {
                    world.play_sound(
                        Sound::UiCartographyTableTakeResult,
                        SoundCategory::Blocks,
                        &position.to_centered_f64(),
                    );
                }
            }) as MapResultPostProcess
        });

        let handler: SharedScreenHandler = Arc::new(Mutex::new(
            CartographyTableScreenHandler::new_with_map_callbacks(
                sync_id,
                player_inventory,
                map_info,
                post_process,
            ),
        ));
        Some(handler)
    }

    fn get_display_name(&self) -> TextComponent {
        TextComponent::translate(translation::java::CONTAINER_CARTOGRAPHY_TABLE, [])
    }
}

/// Vanilla `MapItem.getSavedData`: the stack's `map_id` component is looked up
/// in the server's `MapManager`; a missing id or data is `null`.
fn map_saved_data_info(
    world: &Arc<crate::world::World>,
    stack: &ItemStack,
) -> Option<CartographyMapInfo> {
    let map_id = stack.get_data_component::<MapIdImpl>().map(|id| id.id)?;
    let server = world.server.upgrade()?;
    let map = server.map_manager.get_map(map_id)?;
    let data = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Some(CartographyMapInfo {
        locked: data.locked,
        scale: data.scale.clamp(0, 4),
    })
}

/// Vanilla `MapItem.onCraftedPostProcess`: SCALE/LOCK remove the
/// `map_post_processing` component, create the new map data
/// (`MapItemSavedData.scaled()` / `.locked()`) and stamp a fresh map id.
fn map_on_crafted_post_process(world: &Arc<crate::world::World>, stack: &mut ItemStack) {
    let processing = stack
        .get_data_component::<rocketmc_data::data_component_impl::MapPostProcessingImpl>()
        .and_then(|post| post.processing);
    stack.remove_data_component(DataComponent::MapPostProcessing);

    let Some(processing) = processing else {
        return;
    };
    let Some(server) = world.server.upgrade() else {
        return;
    };
    let Some(map_id) = stack.get_data_component::<MapIdImpl>().map(|id| id.id) else {
        return;
    };
    let Some(data_arc) = server.map_manager.get_map(map_id) else {
        return;
    };
    let data = data_arc
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let new_map_id;
    match processing {
        MapPostProcessing::Scale => {
            // Vanilla `MapItem.scaleMap` + `MapItemSavedData.scaled()`:
            // fresh empty data with scale + 1 (clamped to 4), same centre.
            let new_id = server.next_map_id();
            let new_scale = (data.scale + 1).clamp(0, 4);
            let _ = server.map_manager.create_map(
                new_id,
                data.dimension.clone(),
                data.center_x,
                data.center_z,
                new_scale,
            );
            new_map_id = new_id;
            stack.set_data_component(MapIdImpl { id: new_id });
        }
        MapPostProcessing::Lock => {
            // Vanilla `MapItem.lockMap` + `MapItemSavedData.locked()`:
            // the same data with `locked = true` under a fresh map id.
            let new_id = server.next_map_id();
            let locked = crate::world::map::MapData {
                scale: data.scale,
                locked: true,
                dimension: data.dimension.clone(),
                center_x: data.center_x,
                center_z: data.center_z,
                colors: Box::new(*data.colors),
                decorations: data.decorations.clone(),
                dirty: true,
                fully_updated: data.fully_updated,
            };
            server
                .map_manager
                .maps
                .insert(new_id, Arc::new(Mutex::new(locked)));
            new_map_id = new_id;
            stack.set_data_component(MapIdImpl { id: new_id });
        }
    }
    // Release the source map's lock before plugin handlers can touch maps.
    drop(data);
    server.fire_map_initialize(new_map_id);
}
