use std::sync::Arc;
use std::sync::Mutex;

use crate::block::entities::enchanting_table::EnchantingTableBlockEntity;
use crate::block::registry::BlockActionResult;
use crate::block::{
    BlockBehaviour, GetScreenHandlerFactoryArgs, NormalUseArgs, PathComputationType, PlacedArgs,
};
use rocketmc_data::{
    BlockState,
    tag::{self, Taggable},
    translation,
};
use rocketmc_inventory::enchanting::enchanting_screen_handler::EnchantingTableScreenHandler;
use rocketmc_inventory::player::player_inventory::PlayerInventory;
use rocketmc_inventory::screen_handler::{
    InventoryPlayer, ScreenHandlerFactory, SharedScreenHandler,
};
use rocketmc_inventory::{Inventory, SimpleInventory};
use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::text::TextComponent;

#[rocketmc_block("minecraft:enchanting_table")]
pub struct EnchantingTableBlock;

impl BlockBehaviour for EnchantingTableBlock {
    fn placed(&self, args: PlacedArgs<'_>) {
        let entity = EnchantingTableBlockEntity::new(*args.position);
        args.world.add_block_entity(Arc::new(entity));
    }

    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        if let Some(factory) = self.get_screen_handler_factory(GetScreenHandlerFactoryArgs {
            server: args.server,
            world: args.world,
            block: args.block,
            position: args.position,
            player: args.player,
        }) {
            args.player
                .open_handled_screen(factory.as_ref(), Some(*args.position));
        }
        BlockActionResult::Success
    }

    fn get_screen_handler_factory(
        &self,
        args: GetScreenHandlerFactoryArgs<'_>,
    ) -> Option<Box<dyn ScreenHandlerFactory>> {
        // Vanilla `EnchantingTableBlock.BOOKSHELF_OFFSETS` +
        // `isValidBookShelf`: every position in the two-block-high ring with
        // |dx| == 2 or |dz| == 2 contributes one level of enchanting power
        // when it holds an `#enchantment_power_provider` block AND the
        // halfway block (dx/2, dy, dz/2 — integer division) is an
        // `#enchantment_power_transmitter`.
        let mut bookshelf_count = 0;
        for dx in -2i32..=2 {
            for dz in -2i32..=2 {
                if dx.abs() != 2 && dz.abs() != 2 {
                    continue;
                }
                for dy in 0..=1 {
                    let shelf_pos = args.position.add(dx, dy, dz);
                    if !Self::is_bookshelf(args.world, &shelf_pos) {
                        continue;
                    }
                    let halfway_pos = args.position.add(dx / 2, dy, dz / 2);
                    if Self::is_power_transmitter(args.world, &halfway_pos) {
                        bookshelf_count += 1;
                    }
                }
            }
        }
        let bookshelf_count = bookshelf_count.min(15);

        let seed = args.player.enchantment_seed();
        Some(Box::new(EnchantingTableScreenFactory {
            bookshelf_count,
            seed,
        }))
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}

impl EnchantingTableBlock {
    fn is_bookshelf(world: &Arc<crate::world::World>, pos: &BlockPos) -> bool {
        world
            .get_block(pos)
            .has_tag(&tag::Block::MINECRAFT_ENCHANTMENT_POWER_PROVIDER)
    }

    /// Vanilla `EnchantingTableBlock.isValidBookShelf` only checks the
    /// `#enchantment_power_transmitter` tag — the tag itself decides which
    /// blocks let enchanting power through.
    fn is_power_transmitter(world: &Arc<crate::world::World>, pos: &BlockPos) -> bool {
        world
            .get_block(pos)
            .has_tag(&tag::Block::MINECRAFT_ENCHANTMENT_POWER_TRANSMITTER)
    }
}

struct EnchantingTableScreenFactory {
    bookshelf_count: i32,
    seed: i32,
}

impl ScreenHandlerFactory for EnchantingTableScreenFactory {
    fn create_screen_handler(
        &self,
        sync_id: u8,
        player_inventory: &Arc<PlayerInventory>,
        _player: &dyn InventoryPlayer,
    ) -> Option<SharedScreenHandler> {
        let inventory: Arc<dyn Inventory> = Arc::new(SimpleInventory::new(2));
        let handler = EnchantingTableScreenHandler::new(
            sync_id,
            player_inventory,
            &inventory,
            self.seed,
            self.bookshelf_count,
        );
        let screen_handler_arc = Arc::new(Mutex::new(handler));
        Some(screen_handler_arc as SharedScreenHandler)
    }

    fn get_display_name(&self) -> TextComponent {
        rocketmc_macros::translate_cross!(
            translation::java::CONTAINER_ENCHANT,
            translation::bedrock::CONTAINER_ENCHANT
        )
    }
}
