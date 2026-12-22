use std::sync::Arc;

use crate::block::blocks::dripstone::{self, DripFluid};
use crate::block::registry::BlockActionResult;
use crate::block::{
    BlockBehaviour, BlockMetadata, GetComparatorOutputArgs, OnEntityCollisionArgs,
    OnScheduledTickArgs, PathComputationType, UseWithItemArgs,
};
use crate::entity::EntityBase;
use rocketmc_data::block_properties::WaterCauldronLikeProperties;
use rocketmc_data::damage::DamageType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::potion::Potion;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::Taggable;
use rocketmc_data::world::WorldEvent;
use rocketmc_data::{Block, BlockId, BlockState};
use rocketmc_world::world::BlockFlags;

pub struct CauldronBlock;

impl BlockMetadata for CauldronBlock {
    fn ids() -> Box<[BlockId]> {
        [
            BlockId::CAULDRON,
            BlockId::WATER_CAULDRON,
            BlockId::LAVA_CAULDRON,
            BlockId::POWDER_SNOW_CAULDRON,
        ]
        .into()
    }
}

fn fire_cauldron_change(
    world: &std::sync::Arc<crate::world::World>,
    pos: rocketmc_util::math::position::BlockPos,
    old_level: i32,
    new_level: i32,
    reason: crate::plugin::block::cauldron_level_change::CauldronChangeReason,
    entity: Option<std::sync::Arc<dyn crate::entity::EntityBase>>,
) -> bool {
    let mut event = crate::plugin::block::cauldron_level_change::CauldronLevelChangeEvent {
        block_pos: pos,
        world: world.clone(),
        old_level,
        new_level,
        reason,
        entity,
        cancelled: false,
    };
    if let Some(server) = world.server.upgrade() {
        server.plugin_manager.fire_blocking(&server, &mut event);
    }
    !event.cancelled
}

fn give_item_or_drop(
    player: &crate::entity::player::Player,
    world: &std::sync::Arc<crate::world::World>,
    item: &'static Item,
) {
    give_stack_or_drop(player, world, ItemStack::new(1, item));
}

fn give_stack_or_drop(
    player: &crate::entity::player::Player,
    world: &std::sync::Arc<crate::world::World>,
    mut stack: ItemStack,
) {
    let was_added = player.inventory.insert_stack_anywhere(&mut stack);
    if !was_added && !stack.is_empty() {
        world.drop_stack(&player.position().to_block_pos(), stack);
    }
}

/// Vanilla `CauldronInteractions`: only a plain water bottle (potion
/// contents with the `minecraft:water` potion) can be poured into a cauldron;
/// any other potion just passes through.
fn is_water_bottle(stack: &ItemStack) -> bool {
    stack
        .get_data_component::<rocketmc_data::data_component_impl::PotionContentsImpl>()
        .is_some_and(|contents| contents.potion_id == Some(i32::from(Potion::WATER.id)))
}

/// Vanilla `AbstractCauldronBlock.receiveStalactiteDrip` for all four
/// cauldron variants.
fn receive_stalactite_drip(
    world: &std::sync::Arc<crate::world::World>,
    position: &rocketmc_util::math::position::BlockPos,
    block: &Block,
    fluid: DripFluid,
) {
    let state_id = world.get_block_state_id(position);
    match block.id {
        BlockId::CAULDRON => match fluid {
            DripFluid::Water => {
                let new_state_id = Block::WATER_CAULDRON
                    .from_properties(&[rocketmc_data::Property::Level(1)])
                    .to_state_id(&Block::WATER_CAULDRON);
                world.set_block_state(position, new_state_id, BlockFlags::NOTIFY_ALL);
                world.sync_world_event(WorldEvent::SoundDripWaterIntoCauldron, *position, 0);
            }
            DripFluid::Lava => {
                world.set_block_state(
                    position,
                    Block::LAVA_CAULDRON.default_state.id,
                    BlockFlags::NOTIFY_ALL,
                );
                world.sync_world_event(WorldEvent::SoundDripLavaIntoCauldron, *position, 0);
            }
        },
        BlockId::WATER_CAULDRON => {
            let props = WaterCauldronLikeProperties::from_state_id(state_id);
            if fluid == DripFluid::Water && props.level < 3 {
                let new_state_id = Block::WATER_CAULDRON
                    .from_properties(&[rocketmc_data::Property::Level(props.level + 1)])
                    .to_state_id(&Block::WATER_CAULDRON);
                world.set_block_state(position, new_state_id, BlockFlags::NOTIFY_ALL);
                world.sync_world_event(WorldEvent::SoundDripWaterIntoCauldron, *position, 0);
            }
        }
        _ => {}
    }
}

/// Vanilla `LayeredCauldronBlock.lowerFillLevel`.
fn lower_fill_level(
    world: &std::sync::Arc<crate::world::World>,
    position: &rocketmc_util::math::position::BlockPos,
) {
    let state_id = world.get_block_state_id(position);
    let block = world.get_block(position);
    if block.id != BlockId::WATER_CAULDRON && block.id != BlockId::POWDER_SNOW_CAULDRON {
        return;
    }
    let props = WaterCauldronLikeProperties::from_state_id(state_id);
    if props.level <= 1 {
        world.set_block_state(
            position,
            Block::CAULDRON.default_state.id,
            BlockFlags::NOTIFY_ALL,
        );
    } else {
        let new_state_id = block
            .from_properties(&[rocketmc_data::Property::Level(props.level - 1)])
            .to_state_id(block);
        world.set_block_state(position, new_state_id, BlockFlags::NOTIFY_ALL);
    }
}

impl BlockBehaviour for CauldronBlock {
    #[allow(clippy::too_many_lines)]
    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        let item_id = args.item_stack.item.id;
        let block_id = args.block.id;
        let gamemode = args.player.gamemode.load();

        if block_id == BlockId::CAULDRON {
            if item_id == Item::WATER_BUCKET.id {
                if !fire_cauldron_change(
                    args.world,
                    *args.position,
                    0,
                    3,
                    crate::plugin::block::cauldron_level_change::CauldronChangeReason::BucketEmpty,
                    Some(Arc::clone(args.player) as Arc<dyn crate::entity::EntityBase>),
                ) {
                    return BlockActionResult::Pass;
                }
                let state_id = Block::WATER_CAULDRON
                    .from_properties(&[rocketmc_data::Property::Level(3)])
                    .to_state_id(&Block::WATER_CAULDRON);
                args.world
                    .set_block_state(args.position, state_id, BlockFlags::NOTIFY_ALL);
                args.world.play_sound(
                    Sound::ItemBucketEmpty,
                    SoundCategory::Blocks,
                    &args.position.to_f64(),
                );
                args.item_stack.decrement_unless_creative(gamemode, 1);
                give_item_or_drop(args.player, args.world, &Item::BUCKET);
                args.player.increment_stat(
                    rocketmc_data::statistic::StatisticCategory::Custom,
                    rocketmc_data::statistic::CustomStatistic::FillCauldron as i32,
                    1,
                );
                return BlockActionResult::Success;
            } else if item_id == Item::LAVA_BUCKET.id {
                args.world.set_block_state(
                    args.position,
                    Block::LAVA_CAULDRON.default_state.id,
                    BlockFlags::NOTIFY_ALL,
                );
                args.world.play_sound(
                    Sound::ItemBucketEmptyLava,
                    SoundCategory::Blocks,
                    &args.position.to_f64(),
                );
                args.item_stack.decrement_unless_creative(gamemode, 1);
                give_item_or_drop(args.player, args.world, &Item::BUCKET);
                args.player.increment_stat(
                    rocketmc_data::statistic::StatisticCategory::Custom,
                    rocketmc_data::statistic::CustomStatistic::FillCauldron as i32,
                    1,
                );
                return BlockActionResult::Success;
            } else if item_id == Item::POWDER_SNOW_BUCKET.id {
                let state_id = Block::POWDER_SNOW_CAULDRON
                    .from_properties(&[rocketmc_data::Property::Level(3)])
                    .to_state_id(&Block::POWDER_SNOW_CAULDRON);
                args.world
                    .set_block_state(args.position, state_id, BlockFlags::NOTIFY_ALL);
                args.world.play_sound(
                    Sound::ItemBucketEmptyPowderSnow,
                    SoundCategory::Blocks,
                    &args.position.to_f64(),
                );
                args.item_stack.decrement_unless_creative(gamemode, 1);
                give_item_or_drop(args.player, args.world, &Item::BUCKET);
                args.player.increment_stat(
                    rocketmc_data::statistic::StatisticCategory::Custom,
                    rocketmc_data::statistic::CustomStatistic::FillCauldron as i32,
                    1,
                );
                return BlockActionResult::Success;
            } else if item_id == Item::POTION.id && is_water_bottle(args.item_stack) {
                let state_id = Block::WATER_CAULDRON
                    .from_properties(&[rocketmc_data::Property::Level(1)])
                    .to_state_id(&Block::WATER_CAULDRON);
                args.world
                    .set_block_state(args.position, state_id, BlockFlags::NOTIFY_ALL);
                args.world.play_sound(
                    Sound::ItemBottleEmpty,
                    SoundCategory::Blocks,
                    &args.position.to_f64(),
                );
                args.item_stack.decrement_unless_creative(gamemode, 1);
                give_item_or_drop(args.player, args.world, &Item::GLASS_BOTTLE);
                args.player.increment_stat(
                    rocketmc_data::statistic::StatisticCategory::Custom,
                    rocketmc_data::statistic::CustomStatistic::UseCauldron as i32,
                    1,
                );
                return BlockActionResult::Success;
            }
        }

        if item_id == Item::BUCKET.id {
            let state_id = args.world.get_block_state_id(args.position);
            let (filled_item, sound) = if block_id == BlockId::WATER_CAULDRON {
                let props = WaterCauldronLikeProperties::from_state_id(state_id);
                if props.level == 3 {
                    (Some(&Item::WATER_BUCKET), Sound::ItemBucketFill)
                } else {
                    (None, Sound::ItemBucketFill)
                }
            } else if block_id == BlockId::LAVA_CAULDRON {
                (Some(&Item::LAVA_BUCKET), Sound::ItemBucketFillLava)
            } else if block_id == BlockId::POWDER_SNOW_CAULDRON {
                let props = WaterCauldronLikeProperties::from_state_id(state_id);
                if props.level == 3 {
                    (
                        Some(&Item::POWDER_SNOW_BUCKET),
                        Sound::ItemBucketFillPowderSnow,
                    )
                } else {
                    (None, Sound::ItemBucketFillPowderSnow)
                }
            } else {
                (None, Sound::ItemBucketFill)
            };

            if let Some(result_item) = filled_item {
                args.world.set_block_state(
                    args.position,
                    Block::CAULDRON.default_state.id,
                    BlockFlags::NOTIFY_ALL,
                );
                args.world
                    .play_sound(sound, SoundCategory::Blocks, &args.position.to_f64());
                args.item_stack.decrement_unless_creative(gamemode, 1);
                give_item_or_drop(args.player, args.world, result_item);
                args.player.increment_stat(
                    rocketmc_data::statistic::StatisticCategory::Custom,
                    rocketmc_data::statistic::CustomStatistic::UseCauldron as i32,
                    1,
                );
                return BlockActionResult::Success;
            }
        }

        if block_id == BlockId::WATER_CAULDRON {
            let state_id = args.world.get_block_state_id(args.position);
            let props = WaterCauldronLikeProperties::from_state_id(state_id);
            if props.level > 0 {
                if item_id == Item::POTION.id && props.level < 3 && is_water_bottle(args.item_stack)
                {
                    let next_level = props.level + 1;
                    let new_state_id = Block::WATER_CAULDRON
                        .from_properties(&[rocketmc_data::Property::Level(next_level)])
                        .to_state_id(&Block::WATER_CAULDRON);
                    args.world
                        .set_block_state(args.position, new_state_id, BlockFlags::NOTIFY_ALL);
                    args.world.play_sound(
                        Sound::ItemBottleEmpty,
                        SoundCategory::Blocks,
                        &args.position.to_f64(),
                    );
                    args.item_stack.decrement_unless_creative(gamemode, 1);
                    give_item_or_drop(args.player, args.world, &Item::GLASS_BOTTLE);
                    args.player.increment_stat(
                        rocketmc_data::statistic::StatisticCategory::Custom,
                        rocketmc_data::statistic::CustomStatistic::UseCauldron as i32,
                        1,
                    );
                    return BlockActionResult::Success;
                }

                if item_id == Item::GLASS_BOTTLE.id {
                    let next_level = props.level - 1;
                    if next_level > 0 {
                        let new_state_id = Block::WATER_CAULDRON
                            .from_properties(&[rocketmc_data::Property::Level(next_level)])
                            .to_state_id(&Block::WATER_CAULDRON);
                        args.world.set_block_state(
                            args.position,
                            new_state_id,
                            BlockFlags::NOTIFY_ALL,
                        );
                    } else {
                        args.world.set_block_state(
                            args.position,
                            Block::CAULDRON.default_state.id,
                            BlockFlags::NOTIFY_ALL,
                        );
                    }
                    args.world.play_sound(
                        Sound::ItemBottleFill,
                        SoundCategory::Blocks,
                        &args.position.to_f64(),
                    );
                    args.item_stack.decrement_unless_creative(gamemode, 1);
                    give_stack_or_drop(
                        args.player,
                        args.world,
                        crate::item::items::glass_bottle::water_bottle(),
                    );
                    args.player.increment_stat(
                        rocketmc_data::statistic::StatisticCategory::Custom,
                        rocketmc_data::statistic::CustomStatistic::UseCauldron as i32,
                        1,
                    );
                    return BlockActionResult::Success;
                }

                if args
                    .item_stack
                    .item
                    .has_tag(&rocketmc_data::tag::Item::MINECRAFT_SHULKER_BOXES)
                    && args.item_stack.item.id != Item::SHULKER_BOX.id
                {
                    let next_level = props.level - 1;
                    if next_level > 0 {
                        let new_state_id = Block::WATER_CAULDRON
                            .from_properties(&[rocketmc_data::Property::Level(next_level)])
                            .to_state_id(&Block::WATER_CAULDRON);
                        args.world.set_block_state(
                            args.position,
                            new_state_id,
                            BlockFlags::NOTIFY_ALL,
                        );
                    } else {
                        args.world.set_block_state(
                            args.position,
                            Block::CAULDRON.default_state.id,
                            BlockFlags::NOTIFY_ALL,
                        );
                    }
                    args.item_stack.item = &Item::SHULKER_BOX;
                    args.player.increment_stat(
                        rocketmc_data::statistic::StatisticCategory::Custom,
                        rocketmc_data::statistic::CustomStatistic::CleanShulkerBox as i32,
                        1,
                    );
                    return BlockActionResult::Success;
                }

                if let Some(patterns) = args
                    .item_stack
                    .get_data_component::<rocketmc_data::data_component_impl::BannerPatternsImpl>(
                ) && !patterns.layers.is_empty()
                {
                    let next_level = props.level - 1;
                    if next_level > 0 {
                        let new_state_id = Block::WATER_CAULDRON
                            .from_properties(&[rocketmc_data::Property::Level(next_level)])
                            .to_state_id(&Block::WATER_CAULDRON);
                        args.world.set_block_state(
                            args.position,
                            new_state_id,
                            BlockFlags::NOTIFY_ALL,
                        );
                    } else {
                        args.world.set_block_state(
                            args.position,
                            Block::CAULDRON.default_state.id,
                            BlockFlags::NOTIFY_ALL,
                        );
                    }
                    // Vanilla `CauldronInteractions.bannerInteraction` removes
                    // only the last (topmost) pattern layer
                    // (`BannerPatternLayers.removeLast`), not the whole
                    // component.
                    let mut cleaned = patterns.clone();
                    cleaned.layers.pop();
                    args.item_stack.set_data_component(cleaned);
                    args.player.increment_stat(
                        rocketmc_data::statistic::StatisticCategory::Custom,
                        rocketmc_data::statistic::CustomStatistic::CleanBanner as i32,
                        1,
                    );
                    return BlockActionResult::Success;
                }

                if args
                    .item_stack
                    .get_data_component::<rocketmc_data::data_component_impl::DyedColorImpl>()
                    .is_some()
                {
                    let next_level = props.level - 1;
                    if next_level > 0 {
                        let new_state_id = Block::WATER_CAULDRON
                            .from_properties(&[rocketmc_data::Property::Level(next_level)])
                            .to_state_id(&Block::WATER_CAULDRON);
                        args.world.set_block_state(
                            args.position,
                            new_state_id,
                            BlockFlags::NOTIFY_ALL,
                        );
                    } else {
                        args.world.set_block_state(
                            args.position,
                            Block::CAULDRON.default_state.id,
                            BlockFlags::NOTIFY_ALL,
                        );
                    }
                    args.item_stack.remove_data_component(
                        rocketmc_data::data_component::DataComponent::DyedColor,
                    );
                    args.player.increment_stat(
                        rocketmc_data::statistic::StatisticCategory::Custom,
                        rocketmc_data::statistic::CustomStatistic::CleanArmor as i32,
                        1,
                    );
                    return BlockActionResult::Success;
                }
            }
        }

        BlockActionResult::PassToDefaultBlockAction
    }

    fn get_comparator_output(&self, args: GetComparatorOutputArgs<'_>) -> Option<u8> {
        match args.block.id {
            BlockId::WATER_CAULDRON | BlockId::POWDER_SNOW_CAULDRON => {
                let state_id = args.world.get_block_state_id(args.position);
                let props = WaterCauldronLikeProperties::from_state_id(state_id);
                Some(props.level)
            }
            BlockId::LAVA_CAULDRON => Some(3),
            _ => Some(0),
        }
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        // Vanilla `AbstractCauldronBlock.tick`: a stalactite above schedules
        // this tick after a drip; re-derive the fluid and fill.
        if let Some(tip) = dripstone::find_stalactite_tip_above_cauldron(args.world, args.position)
            && let Some(fluid) = dripstone::get_cauldron_fill_fluid(args.world, &tip)
            && dripstone::can_receive_stalactite_drip(args.block, fluid)
        {
            receive_stalactite_drip(args.world, args.position, args.block, fluid);
        }
    }

    fn on_entity_collision(&self, args: OnEntityCollisionArgs<'_>) {
        let entity = args.entity.get_entity();
        match args.block.id {
            // Vanilla `LavaCauldronBlock.entityInside`: standing in a lava
            // cauldron burns like lava does.
            BlockId::LAVA_CAULDRON => {
                entity.clear_freeze();
                if !entity.is_fire_immune() {
                    args.entity.set_on_fire_for_by_block(15.0, *args.position);
                    entity.damage(args.entity, 4.0, DamageType::LAVA);
                }
            }
            // Vanilla `LayeredCauldronBlock.entityInside`: water and powder
            // snow cauldrons extinguish burning entities, consuming one
            // level (a powder snow cauldron becomes a water cauldron).
            BlockId::WATER_CAULDRON | BlockId::POWDER_SNOW_CAULDRON
                if entity.fire_ticks.load(std::sync::atomic::Ordering::Relaxed) > 0 =>
            {
                if args.block.id == BlockId::POWDER_SNOW_CAULDRON {
                    let props = WaterCauldronLikeProperties::from_state_id(args.state.id);
                    let new_state_id = Block::WATER_CAULDRON
                        .from_properties(&[rocketmc_data::Property::Level(props.level)])
                        .to_state_id(&Block::WATER_CAULDRON);
                    args.world
                        .set_block_state(args.position, new_state_id, BlockFlags::NOTIFY_ALL);
                } else {
                    lower_fill_level(args.world, args.position);
                }
                entity.extinguish_with_sound();
            }
            _ => {}
        }
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}
