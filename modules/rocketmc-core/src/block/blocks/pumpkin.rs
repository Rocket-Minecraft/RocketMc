use crate::block::UseWithItemArgs;
use crate::block::registry::BlockActionResult;
use crate::entity::Entity;
use crate::entity::item::ItemEntity;
use rocketmc_data::Block;
use rocketmc_data::block_properties::WallTorchLikeProperties;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_macros::rocketmc_block;
use rocketmc_world::world::BlockFlags;
use std::sync::Arc;

#[rocketmc_block("minecraft:pumpkin")]
pub struct PumpkinBlock;

impl crate::block::BlockBehaviour for PumpkinBlock {
    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        if args.item_stack.item != &Item::SHEARS {
            return BlockActionResult::PassToDefaultBlockAction;
        }
        let mut props = WallTorchLikeProperties::default(&Block::CARVED_PUMPKIN);
        props.facing = args.hit.face.to_horizontal_facing().unwrap_or_else(|| {
            args.player
                .living_entity
                .entity
                .get_horizontal_facing()
                .opposite()
        });
        args.world.play_sound(
            rocketmc_data::sound::Sound::BlockPumpkinCarve,
            rocketmc_data::sound::SoundCategory::Blocks,
            &args.position.to_f64(),
        );
        args.world.set_block_state(
            args.position,
            props.to_state_id(&Block::CARVED_PUMPKIN),
            BlockFlags::NOTIFY_ALL,
        );
        let entity = Entity::new(
            args.world.clone(),
            args.position.to_centered_f64(),
            &EntityType::ITEM,
        );
        let item_entity = Arc::new(ItemEntity::new(
            entity,
            ItemStack::new(4, &Item::PUMPKIN_SEEDS),
        ));
        args.world.spawn_entity(item_entity);
        args.player.damage_item_in_slot(args.equipment_slot, 1);
        args.world.emit_game_event(
            rocketmc_data::game_event::GameEvent::Shear.name(),
            args.position.to_centered_f64(),
        );
        args.player.increment_stat(
            rocketmc_data::statistic::StatisticCategory::Used,
            i32::from(Item::SHEARS.id),
            1,
        );
        BlockActionResult::Success
    }
}
