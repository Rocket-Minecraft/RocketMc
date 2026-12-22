use std::any::Any;
use std::sync::Arc;

use crate::{
    block::{
        BlockBehaviour, GetComparatorOutputArgs, NormalUseArgs, OnScheduledTickArgs,
        PathComputationType, PlacedArgs, UseWithItemArgs, registry::BlockActionResult,
    },
    entity::{Entity, EntityBase, item::ItemEntity},
    world::{World, game_event::GameEventContext},
};
use rand::RngExt;
use rocketmc_data::{
    Block, BlockDirection, BlockState, BlockStateId,
    block_properties::ComposterLikeProperties,
    data_component_impl::CompostableImpl,
    entity::EntityType,
    game_event::GameEvent,
    item::Item,
    item_stack::ItemStack,
    sound::{Sound, SoundCategory},
    world::WorldEvent,
};
use rocketmc_inventory::screen_handler::InventoryPlayer;
use rocketmc_inventory::{Clearable, Inventory};
use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::{tick::TickPriority, world::BlockFlags};

#[rocketmc_block("minecraft:composter")]
pub struct ComposterBlock;

impl BlockBehaviour for ComposterBlock {
    fn placed(&self, args: PlacedArgs<'_>) {
        if ComposterLikeProperties::from_state_id(args.state_id).level == 7 {
            args.world
                .schedule_block_tick(args.block, *args.position, 20, TickPriority::Normal);
        }
    }

    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        let state_id = args.world.get_block_state_id(args.position);
        let props = ComposterLikeProperties::from_state_id(state_id);
        if props.level == 8 {
            Self::extract_produce(None, state_id, args.world, args.position);
            return BlockActionResult::Success;
        }

        BlockActionResult::Pass
    }

    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        let state_id = args.world.get_block_state_id(args.position);
        let level = ComposterLikeProperties::from_state_id(state_id).level;

        let item_stack = &mut *args.item_stack;
        if item_stack.get_data_component::<CompostableImpl>().is_some() && level < 8 {
            if level < 7 {
                let count = item_stack.item_count;
                let new_state_id =
                    Self::insert_item(None, state_id, args.world, item_stack, args.position);
                if args.player.has_infinite_materials() {
                    item_stack.set_count(count);
                }
                args.world.sync_world_event(
                    WorldEvent::ComposterFill,
                    *args.position,
                    i32::from(new_state_id != state_id),
                );
            }
            return BlockActionResult::Success;
        }

        BlockActionResult::PassToDefaultBlockAction
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        let state_id = args.world.get_block_state_id(args.position);
        let props = ComposterLikeProperties::from_state_id(state_id);
        let level = props.level;
        if level == 7 {
            self.update_level_composter(args.world, args.position, state_id, args.block, level + 1);
            args.world.play_sound_fine(
                Sound::BlockComposterReady,
                SoundCategory::Blocks,
                &args.position.to_centered_f64(),
                1.0,
                1.0,
            );
        }
    }

    fn get_comparator_output(&self, args: GetComparatorOutputArgs<'_>) -> Option<u8> {
        let props = ComposterLikeProperties::from_state_id(args.state.id);
        Some(props.level)
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}

impl ComposterBlock {
    pub fn insert_item(
        source: Option<&dyn EntityBase>,
        state_id: BlockStateId,
        world: &Arc<World>,
        stack: &mut ItemStack,
        pos: &BlockPos,
    ) -> BlockStateId {
        let level = ComposterLikeProperties::from_state_id(state_id).level;
        let Some(chance) = stack
            .get_data_component::<CompostableImpl>()
            .map(|compostable| compostable.chance)
        else {
            return state_id;
        };
        if level >= 7 {
            return state_id;
        }

        // Vanilla `ComposterBlock.addItem`: the item is always consumed, but the
        // level only rises when `random.nextFloat() < chance`. There is no
        // first-layer bypass.
        let increased = rand::rng().random_bool(f64::from(chance));
        stack.decrement(1);
        if !increased {
            return state_id;
        }

        let block = Block::from_state_id(state_id);
        Self::set_level_with_source(source, world, pos, state_id, block, level + 1)
    }

    fn set_level_with_source(
        source: Option<&dyn EntityBase>,
        world: &Arc<World>,
        location: &BlockPos,
        state_id: BlockStateId,
        block: &Block,
        level: u8,
    ) -> BlockStateId {
        let mut props = ComposterLikeProperties::from_state_id(state_id);
        props.level = level;
        let new_state_id = props.to_state_id(block);
        world.set_block_state(location, new_state_id, BlockFlags::NOTIFY_ALL);
        world.emit_game_event_with_context(
            GameEvent::BlockChange.name(),
            location.to_centered_f64(),
            &GameEventContext {
                source_entity: source,
            },
        );
        if level == 7 {
            world.schedule_block_tick(block, *location, 20, TickPriority::Normal);
        }
        new_state_id
    }

    pub fn extract_produce(
        source: Option<&dyn EntityBase>,
        state_id: BlockStateId,
        world: &Arc<World>,
        location: &BlockPos,
    ) -> BlockStateId {
        let block = Block::from_state_id(state_id);
        // Vanilla 26.3 `ComposterBlock.extractProduce` (verified against the
        // decompiled jar): the harvest is `new ItemStack(Items.BONE_MEAL)` —
        // exactly one bone meal, no loot table and no random count — spawned
        // at `Vec3.atLowerCornerWithOffset(pos, 0.5, 1.01, 0.5)` with
        // `offsetRandomXZ(random, 0.7F)`, which is
        // `add((nextFloat() - 0.5) * 0.7, 0.0, (nextFloat() - 0.5) * 0.7)`:
        // X and Z jitter by ±0.35, the height stays fixed at 1.01 above the
        // block. The hopper-side `OutputContainer` is constructed with the
        // same single-item stack.
        let item_position = {
            let mut rng = rand::rng();
            location.to_centered_f64().add_raw(
                rng.random_range(-0.35..=0.35),
                0.51,
                rng.random_range(-0.35..=0.35),
            )
        };

        let item_entity = ItemEntity::new(
            Entity::new(world.clone(), item_position, &EntityType::ITEM),
            ItemStack::new(1, &Item::BONE_MEAL),
        );

        world.spawn_entity(Arc::new(item_entity));
        let empty_state_id =
            Self::set_level_with_source(source, world, location, state_id, block, 0);
        world.play_sound_fine(
            Sound::BlockComposterEmpty,
            SoundCategory::Blocks,
            &location.to_centered_f64(),
            1.0,
            1.0,
        );
        empty_state_id
    }

    pub fn update_level_composter(
        &self,
        world: &Arc<World>,
        location: &BlockPos,
        state_id: BlockStateId,
        block: &Block,
        level: u8,
    ) {
        Self::set_level_with_source(None, world, location, state_id, block, level);
    }

    /// Vanilla `ComposterBlock.empty`: resets the composter to level 0 without
    /// the player-facing sound or item scatter.
    pub fn empty(
        source: Option<&dyn EntityBase>,
        state_id: BlockStateId,
        world: &Arc<World>,
        location: &BlockPos,
    ) -> BlockStateId {
        let block = Block::from_state_id(state_id);
        Self::set_level_with_source(source, world, location, state_id, block, 0)
    }
}

/// Vanilla `ComposterBlock.InputContainer`: the container a hopper sees when
/// it looks at a not-yet-full composter. Items may only be inserted through
/// the top face; inserting runs the vanilla `addLayer` chance logic and
/// consumes the item.
pub struct ComposterInputContainer {
    world: Arc<World>,
    position: BlockPos,
}

impl ComposterInputContainer {
    #[must_use]
    pub const fn new(world: Arc<World>, position: BlockPos) -> Self {
        Self { world, position }
    }
}

impl Inventory for ComposterInputContainer {
    fn size(&self) -> usize {
        1
    }

    fn is_empty(&self) -> bool {
        true
    }

    fn get_stack(&self, _slot: usize) -> ItemStack {
        ItemStack::EMPTY.clone()
    }

    fn remove_stack(&self, _slot: usize) -> ItemStack {
        ItemStack::EMPTY.clone()
    }

    fn remove_stack_specific(&self, _slot: usize, _amount: u8) -> ItemStack {
        ItemStack::EMPTY.clone()
    }

    fn set_stack(&self, _slot: usize, stack: ItemStack) {
        // Vanilla `InputContainer.setChanged`: consume the item through the
        // chance-based `addLayer` and announce the fill as a world event.
        let state_id = self.world.get_block_state_id(&self.position);
        let mut stack = stack;
        let new_state_id =
            ComposterBlock::insert_item(None, state_id, &self.world, &mut stack, &self.position);
        self.world.sync_world_event(
            WorldEvent::ComposterFill,
            self.position,
            i32::from(new_state_id != state_id),
        );
    }

    fn get_max_count_per_stack(&self) -> u8 {
        1
    }

    fn can_insert_through_face(
        &self,
        _slot: usize,
        stack: &ItemStack,
        direction: Option<BlockDirection>,
    ) -> bool {
        // Vanilla `InputContainer.canPlaceItemThroughFace`: only through the
        // top face and only compostable items.
        matches!(direction, Some(BlockDirection::Up))
            && stack.get_data_component::<CompostableImpl>().is_some()
    }

    fn can_take_through_face(
        &self,
        _slot: usize,
        _stack: &ItemStack,
        _direction: BlockDirection,
    ) -> bool {
        false
    }

    fn mark_dirty(&self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Clearable for ComposterInputContainer {
    fn clear(&self) {}
}

/// Vanilla `ComposterBlock.OutputContainer`: the container a hopper sees when
/// it looks at a full composter. Bone meal can be pulled through the bottom
/// face; taking it empties the composter.
pub struct ComposterOutputContainer {
    world: Arc<World>,
    position: BlockPos,
}

impl ComposterOutputContainer {
    #[must_use]
    pub const fn new(world: Arc<World>, position: BlockPos) -> Self {
        Self { world, position }
    }

    fn is_full(&self) -> bool {
        ComposterLikeProperties::from_state_id(self.world.get_block_state_id(&self.position)).level
            == 8
    }
}

impl Inventory for ComposterOutputContainer {
    fn size(&self) -> usize {
        1
    }

    fn is_empty(&self) -> bool {
        !self.is_full()
    }

    fn get_stack(&self, _slot: usize) -> ItemStack {
        if self.is_full() {
            ItemStack::new(1, &Item::BONE_MEAL)
        } else {
            ItemStack::EMPTY.clone()
        }
    }

    fn remove_stack(&self, _slot: usize) -> ItemStack {
        if self.is_full() {
            ItemStack::new(1, &Item::BONE_MEAL)
        } else {
            ItemStack::EMPTY.clone()
        }
    }

    fn remove_stack_specific(&self, _slot: usize, _amount: u8) -> ItemStack {
        self.remove_stack(0)
    }

    fn set_stack(&self, _slot: usize, stack: ItemStack) {
        // Vanilla `OutputContainer.setChanged`: once the bone meal left the
        // container the composter resets to level 0.
        if stack.is_empty() {
            let state_id = self.world.get_block_state_id(&self.position);
            if ComposterLikeProperties::from_state_id(state_id).level == 8 {
                ComposterBlock::empty(None, state_id, &self.world, &self.position);
            }
        }
    }

    fn get_max_count_per_stack(&self) -> u8 {
        1
    }

    fn can_insert_through_face(
        &self,
        _slot: usize,
        _stack: &ItemStack,
        _direction: Option<BlockDirection>,
    ) -> bool {
        false
    }

    fn can_take_through_face(
        &self,
        _slot: usize,
        stack: &ItemStack,
        direction: BlockDirection,
    ) -> bool {
        // Vanilla `OutputContainer.canTakeItemThroughFace`: bone meal through
        // the bottom face.
        direction == BlockDirection::Down && stack.item.id == Item::BONE_MEAL.id
    }

    fn mark_dirty(&self) {}

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Clearable for ComposterOutputContainer {
    fn clear(&self) {}
}
