use rocketmc_data::Block;
use rocketmc_data::block_properties::ChiseledBookshelfLikeProperties;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::tag::Taggable;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use std::any::Any;
use std::sync::{OnceLock, RwLock, Weak};
use std::{
    array::from_fn,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicI8, Ordering},
    },
};
use tracing::warn;

use crate::{
    block::entities::BlockEntity,
    world::{BlockFlags, World},
};
use rocketmc_inventory::{Clearable, Inventory, sync_write_items_to_nbt};

pub struct ChiseledBookshelfBlockEntity {
    pub position: BlockPos,
    pub items: RwLock<[ItemStack; Self::INVENTORY_SIZE]>,
    pub last_interacted_slot: AtomicI8,
    pub dirty: AtomicBool,
    pub comparator_dirty: AtomicBool,
    /// Cached world so container-driven changes (hoppers) can refresh the
    /// `slot_X_occupied` block state like vanilla `updateState`.
    world: OnceLock<Weak<World>>,
}

const LAST_INTERACTED_SLOT: &str = "last_interacted_slot";

impl BlockEntity for ChiseledBookshelfBlockEntity {
    fn resource_location(&self) -> &'static str {
        Self::ID
    }

    fn get_position(&self) -> BlockPos {
        self.position
    }

    fn from_nbt(nbt: &NbtCompound, position: BlockPos) -> Self
    where
        Self: Sized,
    {
        let mut bookshelf = Self {
            position,
            items: RwLock::new(from_fn(|_| ItemStack::EMPTY.clone())),
            last_interacted_slot: AtomicI8::new(-1),
            dirty: AtomicBool::new(false),
            comparator_dirty: AtomicBool::new(false),
            world: OnceLock::new(),
        };
        rocketmc_inventory::sync_read_items_from_nbt(
            nbt,
            bookshelf
                .items
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if let Some(slot) = nbt.get_int(LAST_INTERACTED_SLOT) {
            bookshelf
                .last_interacted_slot
                .store(slot as i8, Ordering::Relaxed);
        }

        bookshelf
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        let items = self
            .items
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        sync_write_items_to_nbt(items.as_slice(), nbt);
        nbt.put_int(
            LAST_INTERACTED_SLOT,
            i32::from(self.last_interacted_slot.load(Ordering::Relaxed)),
        );
    }

    fn get_inventory(self: Arc<Self>) -> Option<Arc<dyn Inventory>> {
        Some(self as Arc<dyn Inventory>)
    }

    fn is_comparator_dirty(&self) -> bool {
        self.comparator_dirty.load(Ordering::Relaxed)
    }

    fn clear_comparator_dirty(&self) {
        self.comparator_dirty.store(false, Ordering::Relaxed);
    }

    fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Relaxed)
    }

    fn clear_dirty(&self) {
        self.dirty.store(false, Ordering::Relaxed);
    }

    fn bedrock_block_actor_data(
        &self,
        _state_id: rocketmc_data::BlockStateId,
    ) -> Option<NbtCompound> {
        let items = self.items.try_read().ok()?;
        Some(
            super::bedrock::BedrockBlockActorBuilder::new("ChiseledBookshelf", self.position)
                .put_list(
                    "Items",
                    super::bedrock::build_bedrock_slot_items(items.as_slice()),
                )
                .put_int(
                    "LastInteractedSlot",
                    i32::from(self.last_interacted_slot.load(Ordering::Relaxed)),
                )
                .finish(),
        )
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl ChiseledBookshelfBlockEntity {
    pub const INVENTORY_SIZE: usize = 6;
    pub const ID: &'static str = "minecraft:chiseled_bookshelf";

    #[must_use]
    pub fn new(position: BlockPos) -> Self {
        Self {
            position,
            items: RwLock::new(from_fn(|_| ItemStack::EMPTY.clone())),
            last_interacted_slot: AtomicI8::new(-1),
            dirty: AtomicBool::new(false),
            comparator_dirty: AtomicBool::new(false),
            world: OnceLock::new(),
        }
    }

    /// Caches the world so container-driven changes (hoppers) can refresh
    /// the block state without waiting for a tick.
    pub fn set_world(&self, world: &Arc<World>) {
        self.world.get_or_init(|| Arc::downgrade(world));
    }

    fn cached_world(&self) -> Option<Arc<World>> {
        self.world.get().and_then(Weak::upgrade)
    }

    /// Vanilla `ChiseledBookShelfBlockEntity.updateState`: records the last
    /// interacted slot, recomputes *all six* `slot_X_occupied` properties from
    /// the current items, writes the state and emits `block_change` so sculk
    /// sensors hear the change. Called for every item mutation, including
    /// container-driven ones (hoppers).
    pub fn refresh_state_after_change(&self, interacted_slot: i8) {
        // Vanilla `ChiseledBookShelfBlockEntity.updateState` rejects slots
        // outside 0..6 (logging an error) without touching the state.
        if !(0..Self::INVENTORY_SIZE as i8).contains(&interacted_slot) {
            warn!(
                "Expected slot 0-5, got {interacted_slot} for chiseled bookshelf at {:?}",
                self.position
            );
            return;
        }

        let Some(world) = self.cached_world() else {
            return;
        };
        let state_id = world.get_block_state_id(&self.position);
        let block = Block::from_state_id(state_id);
        if block.id != Block::CHISELED_BOOKSHELF.id {
            return;
        }

        self.last_interacted_slot
            .store(interacted_slot, Ordering::Relaxed);

        let items = self
            .items
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut properties = ChiseledBookshelfLikeProperties::from_state_id(state_id);
        properties.slot_0_occupied = !items[0].is_empty();
        properties.slot_1_occupied = !items[1].is_empty();
        properties.slot_2_occupied = !items[2].is_empty();
        properties.slot_3_occupied = !items[3].is_empty();
        properties.slot_4_occupied = !items[4].is_empty();
        properties.slot_5_occupied = !items[5].is_empty();
        drop(items);

        let new_state_id = properties.to_state_id(&Block::CHISELED_BOOKSHELF);
        if new_state_id != state_id {
            // Vanilla `setBlockAndUpdate` (flag 3: neighbours + listeners).
            world.set_block_state(&self.position, new_state_id, BlockFlags::NOTIFY_ALL);
        }
        world.emit_game_event(
            rocketmc_data::game_event::GameEvent::BlockChange.name(),
            self.position.to_centered_f64(),
        );
    }

    pub fn update_state(
        &self,
        _properties: ChiseledBookshelfLikeProperties,
        world: &Arc<World>,
        slot: usize,
    ) {
        // `setChanged`-style entry used by the player interaction paths:
        // caching the world lets hopper-driven changes refresh the state too.
        self.set_world(world);
        self.refresh_state_after_change(slot as i8);
    }

    /// Vanilla `ChiseledBookShelfBlockEntity.setItem`: refuses non-book
    /// stacks (the item is silently not stored) and refreshes the state when
    /// a book lands in `slot`.
    pub fn set_book(&self, slot: usize, stack: ItemStack) {
        if !stack.is_empty() && !Self::accepts_item_type(&stack) {
            return;
        }
        let mut items = self
            .items
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        items[slot] = stack;
        drop(items);
        self.mark_dirty();
        self.refresh_state_after_change(slot as i8);
    }

    /// Vanilla `ListBackedContainer.canPlaceItem` through
    /// `acceptsItemType`: only `#minecraft:bookshelf_books` fit the slots.
    #[must_use]
    pub fn accepts_item_type(stack: &ItemStack) -> bool {
        stack
            .get_item()
            .has_tag(&rocketmc_data::tag::Item::MINECRAFT_BOOKSHELF_BOOKS)
    }

    /// Vanilla `ChiseledBookShelfBlockEntity.removeItem`: empties the slot
    /// and refreshes the state when something was stored there.
    pub fn remove_book(&self, slot: usize, amount: u8) -> ItemStack {
        let mut items = self
            .items
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let res = if !items[slot].is_empty() && amount > 0 {
            items[slot].split(amount)
        } else {
            ItemStack::EMPTY.clone()
        };
        let had_item = !res.is_empty();
        drop(items);
        self.mark_dirty();
        if had_item {
            self.refresh_state_after_change(slot as i8);
        }
        res
    }
}

impl Inventory for ChiseledBookshelfBlockEntity {
    fn size(&self) -> usize {
        Self::INVENTORY_SIZE
    }

    fn is_empty(&self) -> bool {
        let items = self
            .items
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        items.iter().all(ItemStack::is_empty)
    }

    fn get_stack(&self, slot: usize) -> ItemStack {
        let items = self
            .items
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        items[slot].clone()
    }

    fn remove_stack(&self, slot: usize) -> ItemStack {
        self.remove_stack_specific(slot, u8::MAX)
    }

    /// Vanilla `ChiseledBookShelfBlockEntity.removeItem`: empties the slot
    /// and refreshes the state when something was stored there.
    fn remove_stack_specific(&self, slot: usize, amount: u8) -> ItemStack {
        let mut items = self
            .items
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let res = if !items[slot].is_empty() && amount > 0 {
            items[slot].split(amount)
        } else {
            ItemStack::EMPTY.clone()
        };
        let had_item = !res.is_empty();
        drop(items);
        self.mark_dirty();
        if had_item {
            self.refresh_state_after_change(slot as i8);
        }
        res
    }

    /// Vanilla `ChiseledBookShelfBlockEntity.setItem`: non-book stacks are
    /// refused (nothing is stored), a book in `slot` refreshes the state.
    fn set_stack(&self, slot: usize, stack: ItemStack) {
        self.set_book(slot, stack);
    }

    fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
        self.comparator_dirty.store(true, Ordering::Relaxed);
    }

    /// Vanilla `ChiseledBookShelfBlockEntity.getMaxStackSize`.
    fn get_max_count_per_stack(&self) -> u8 {
        1
    }

    /// Vanilla `ListBackedContainer.canPlaceItem` routed through
    /// `acceptsItemType`: only `#minecraft:bookshelf_books` items may be
    /// inserted (hoppers), and only into a matching/empty slot.
    fn is_valid_slot_for(&self, slot: usize, stack: &ItemStack) -> bool {
        Self::accepts_item_type(stack)
            && (self.get_stack(slot).is_empty()
                || self.get_stack(slot).item_count < self.get_max_count_per_stack())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl Clearable for ChiseledBookshelfBlockEntity {
    fn clear(&self) {
        let mut items = self
            .items
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        items.fill_with(|| ItemStack::EMPTY.clone());
        drop(items);
        self.mark_dirty();
    }
}
