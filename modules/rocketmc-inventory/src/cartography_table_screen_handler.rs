use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::player::player_inventory::PlayerInventory;
use crate::screen_handler::{InventoryPlayer, ScreenHandler, ScreenHandlerBehaviour};
use crate::slot::Slot;

use crate::inventory::Inventory;
use crate::inventory::SimpleInventory;
use rocketmc_data::data_component_impl::{MapIdImpl, MapPostProcessingImpl};
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::screen::WindowType;
use rocketmc_data::statistic::StatisticCategory;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_protocol::java::server::play::SlotActionType;

/// Vanilla `MapItemSavedData` facts needed to build a cartography result.
/// `locked` comes straight from the map data; `scale` is clamped to 0..=4.
#[derive(Clone, Copy, Debug)]
pub struct CartographyMapInfo {
    pub locked: bool,
    pub scale: i8,
}

/// Callback running vanilla `MapItem.onCraftedPostProcess` on the taken
/// result (scale/lock create fresh map data and a new map id).
pub type MapResultPostProcess = Arc<dyn Fn(&mut ItemStack) + Send + Sync>;

/// Looks up the saved data of a map stack (vanilla `MapItem.getSavedData`),
/// returning `None` when the map has no stored data.
pub type MapInfoLookup = Arc<dyn Fn(&ItemStack) -> Option<CartographyMapInfo> + Send + Sync>;

#[must_use]
pub fn is_map_item(stack: &ItemStack) -> bool {
    stack.get_data_component::<MapIdImpl>().is_some() || stack.item.id == Item::FILLED_MAP.id
}

#[must_use]
pub const fn is_additional_item(stack: &ItemStack) -> bool {
    stack.item.id == Item::PAPER.id
        || stack.item.id == Item::MAP.id
        || stack.item.id == Item::GLASS_PANE.id
}

pub struct CartographyTableScreenHandler {
    behaviour: ScreenHandlerBehaviour,
    pub input_inventory: Arc<SimpleInventory>,
    pub output_inventory: Arc<SimpleInventory>,
    /// Vanilla `MapItem.getSavedData` lookup for the `setupResultSlot`
    /// conditions (`locked`, `scale < 4`).
    map_info: Option<MapInfoLookup>,
    /// Vanilla `MapItem.onCraftedPostProcess` applied to a taken result
    /// (SCALE/LOCK get fresh map data and a new map id; the `MAP_POST_PROCESSING`
    /// component is removed).
    result_post_process: Option<MapResultPostProcess>,
}

impl CartographyTableScreenHandler {
    pub const MAP_SLOT: usize = 0;
    pub const ADDITIONAL_SLOT: usize = 1;
    pub const RESULT_SLOT: usize = 2;
    pub const INV_SLOT_START: usize = 3;
    pub const INV_SLOT_END: usize = 30;
    pub const USE_ROW_SLOT_START: usize = 30;
    pub const USE_ROW_SLOT_END: usize = 39;

    pub fn new(sync_id: u8, player_inventory: &Arc<PlayerInventory>) -> Self {
        Self::new_with_map_callbacks(sync_id, player_inventory, None, None)
    }

    /// Vanilla `CartographyTableMenu` reads the map's saved data through the
    /// level (`ContainerLevelAccess`), which this crate cannot reach: the
    /// callbacks are supplied by the caller in `rocketmc-core`.
    #[must_use]
    pub fn new_with_map_callbacks(
        sync_id: u8,
        player_inventory: &Arc<PlayerInventory>,
        map_info: Option<MapInfoLookup>,
        result_post_process: Option<MapResultPostProcess>,
    ) -> Self {
        let behaviour = ScreenHandlerBehaviour::new(sync_id, Some(WindowType::CartographyTable));
        let input_inventory = Arc::new(SimpleInventory::new(2));
        let output_inventory = Arc::new(SimpleInventory::new(1));

        let mut handler = Self {
            behaviour,
            input_inventory: input_inventory.clone(),
            output_inventory: output_inventory.clone(),
            map_info,
            result_post_process: result_post_process.clone(),
        };

        handler.add_slot(Arc::new(CartographyMapSlot::new(
            input_inventory.clone() as Arc<dyn Inventory>,
            0,
        )));
        handler.add_slot(Arc::new(CartographyAdditionalSlot::new(
            input_inventory.clone() as Arc<dyn Inventory>,
            1,
        )));
        handler.add_slot(Arc::new(CartographyResultSlot::new(
            output_inventory as Arc<dyn Inventory>,
            input_inventory as Arc<dyn Inventory>,
            0,
            result_post_process,
        )));

        let player_inventory: Arc<dyn Inventory> = player_inventory.clone();
        handler.add_player_slots(&player_inventory);

        handler
    }

    pub fn slots_changed(&mut self) {
        let map_stack = self.input_inventory.get_stack(0);
        let additional_stack = self.input_inventory.get_stack(1);
        let result_stack = self.output_inventory.get_stack(0);

        if result_stack.is_empty() || (!map_stack.is_empty() && !additional_stack.is_empty()) {
            if !map_stack.is_empty() && !additional_stack.is_empty() {
                self.setup_result_slot();
            }
        } else {
            self.output_inventory.set_stack(0, ItemStack::EMPTY.clone());
        }
    }

    pub fn setup_result_slot(&mut self) {
        let map_stack = self.input_inventory.get_stack(0);
        let additional_stack = self.input_inventory.get_stack(1);

        if !map_stack.is_empty() && !additional_stack.is_empty() && is_map_item(&map_stack) {
            // Vanilla `setupResultSlot` gates on the map's saved data -
            // `MapItem.getSavedData` returning null leaves the result alone.
            let map_info = self.map_info.as_ref().and_then(|lookup| lookup(&map_stack));
            let Some(CartographyMapInfo { locked, scale }) = map_info else {
                self.output_inventory.set_stack(0, ItemStack::EMPTY.clone());
                return;
            };

            let result =
                // Vanilla: `additionalStack.is(Items.PAPER) && mapStack.is(ItemTags.EXTENDABLE_MAPS)
                // && !mapData.locked && mapData.scale < 4` -> SCALE post-processing.
                if additional_stack.item.id == Item::PAPER.id
                    && map_stack
                        .get_item()
                        .has_tag(&tag::Item::MINECRAFT_EXTENDABLE_MAPS)
                    && !locked
                    && scale < 4
                {
                    let mut result = map_stack;
                    result.item_count = 1;
                    result.set_data_component(MapPostProcessingImpl::SCALE);
                    result
                }
                // Vanilla: `additionalStack.is(Items.GLASS_PANE) && !mapData.locked`
                // -> LOCK post-processing.
                else if additional_stack.item.id == Item::GLASS_PANE.id && !locked {
                    let mut result = map_stack;
                    result.item_count = 1;
                    result.set_data_component(MapPostProcessingImpl::LOCK);
                    result
                }
                // Vanilla: any other additional item falls through to the empty-map
                // clone branch; `Items.MAP` copies the map (count 2, shared map id).
                else if additional_stack.item.id == Item::MAP.id {
                    let mut result = map_stack;
                    result.item_count = 2;
                    result
                } else {
                    ItemStack::EMPTY.clone()
                };

            let current_result = self.output_inventory.get_stack(0);
            if !current_result.are_items_and_components_equal(&result) {
                self.output_inventory.set_stack(0, result);
            }
        } else {
            self.output_inventory.set_stack(0, ItemStack::EMPTY.clone());
        }
    }
}

impl ScreenHandler for CartographyTableScreenHandler {
    fn get_behaviour(&self) -> &ScreenHandlerBehaviour {
        &self.behaviour
    }

    fn get_behaviour_mut(&mut self) -> &mut ScreenHandlerBehaviour {
        &mut self.behaviour
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn on_slot_click(
        &mut self,
        slot_index: i32,
        button: i32,
        action_type: SlotActionType,
        player: &dyn InventoryPlayer,
    ) {
        self.internal_on_slot_click(slot_index, button, action_type, player);
        if (0..=2).contains(&slot_index) {
            self.slots_changed();
        }
    }

    fn quick_move(&mut self, player: &dyn InventoryPlayer, slot_index: i32) -> ItemStack {
        let mut clicked = ItemStack::EMPTY.clone();
        let slot = self.get_behaviour().slots.get(slot_index as usize).cloned();

        if let Some(slot) = slot {
            let mut stack = slot.get_cloned_stack();
            if !stack.is_empty() {
                clicked = stack.clone();
                if slot_index == 2 {
                    // Vanilla `ResultSlot.safeClone` -> `onCraftedBy` ->
                    // `onCraftedPostProcess`: the result is processed before it
                    // reaches the inventory.
                    if let Some(post_process) = self.result_post_process.as_ref() {
                        post_process(&mut stack);
                    }
                    if !self.insert_item(player, &mut stack, 3, 39, true) {
                        return ItemStack::EMPTY.clone();
                    }
                    slot.on_quick_move_crafted(stack.clone(), clicked.clone());
                    let mut taken_stack = clicked.clone();
                    taken_stack.set_count(clicked.item_count - stack.item_count);
                    slot.on_take_item(player, &taken_stack);
                } else if slot_index != 1 && slot_index != 0 {
                    if is_map_item(&stack) {
                        if !self.insert_item(player, &mut stack, 0, 1, false) {
                            return ItemStack::EMPTY.clone();
                        }
                    } else if !is_additional_item(&stack) {
                        if (3..30).contains(&slot_index) {
                            if !self.insert_item(player, &mut stack, 30, 39, false) {
                                return ItemStack::EMPTY.clone();
                            }
                        } else if (30..39).contains(&slot_index)
                            && !self.insert_item(player, &mut stack, 3, 30, false)
                        {
                            return ItemStack::EMPTY.clone();
                        }
                    } else if !self.insert_item(player, &mut stack, 1, 2, false) {
                        return ItemStack::EMPTY.clone();
                    }
                } else if !self.insert_item(player, &mut stack, 3, 39, false) {
                    return ItemStack::EMPTY.clone();
                }
                self.slots_changed();

                if stack.is_empty() {
                    slot.set_stack(ItemStack::EMPTY.clone());
                } else {
                    slot.set_stack(stack.clone());
                }

                if stack.item_count == clicked.item_count {
                    return ItemStack::EMPTY.clone();
                }

                self.slots_changed();
            }
        }

        clicked
    }

    fn on_closed(&mut self, player: &dyn InventoryPlayer) {
        self.default_on_closed(player);
        self.drop_inventory(player, self.input_inventory.clone());
    }
}

pub struct CartographyMapSlot {
    inventory: Arc<dyn Inventory>,
    index: usize,
    id: AtomicU8,
}

impl CartographyMapSlot {
    pub fn new(inventory: Arc<dyn Inventory>, index: usize) -> Self {
        Self {
            inventory,
            index,
            id: AtomicU8::new(0),
        }
    }
}

impl Slot for CartographyMapSlot {
    fn get_inventory(&self) -> Arc<dyn Inventory> {
        self.inventory.clone()
    }

    fn get_index(&self) -> usize {
        self.index
    }

    fn set_id(&self, id: usize) {
        self.id.store(id as u8, Ordering::Relaxed);
    }

    fn can_insert(&self, stack: &ItemStack) -> bool {
        is_map_item(stack)
    }

    fn get_stack(&self) -> ItemStack {
        self.inventory.get_stack(self.index)
    }

    fn get_cloned_stack(&self) -> ItemStack {
        self.inventory.get_stack(self.index)
    }

    fn has_stack(&self) -> bool {
        !self.inventory.get_stack(self.index).is_empty()
    }

    fn set_stack(&self, stack: ItemStack) {
        self.inventory.set_stack(self.index, stack);
    }

    // NOTE: no `set_stack_prev` override. The trait default routes through
    // `set_stack_no_callbacks`, which actually writes the stack. A previous
    // no-op override here made every placed map/paper silently vanish from
    // the cursor (vanilla `Slot.safeInsert` -> `setByPlayer`).

    fn mark_dirty(&self) {
        self.inventory.mark_dirty();
    }
}

pub struct CartographyAdditionalSlot {
    inventory: Arc<dyn Inventory>,
    index: usize,
    id: AtomicU8,
}

impl CartographyAdditionalSlot {
    pub fn new(inventory: Arc<dyn Inventory>, index: usize) -> Self {
        Self {
            inventory,
            index,
            id: AtomicU8::new(0),
        }
    }
}

impl Slot for CartographyAdditionalSlot {
    fn get_inventory(&self) -> Arc<dyn Inventory> {
        self.inventory.clone()
    }

    fn get_index(&self) -> usize {
        self.index
    }

    fn set_id(&self, id: usize) {
        self.id.store(id as u8, Ordering::Relaxed);
    }

    fn can_insert(&self, stack: &ItemStack) -> bool {
        is_additional_item(stack)
    }

    fn get_stack(&self) -> ItemStack {
        self.inventory.get_stack(self.index)
    }

    fn get_cloned_stack(&self) -> ItemStack {
        self.inventory.get_stack(self.index)
    }

    fn has_stack(&self) -> bool {
        !self.inventory.get_stack(self.index).is_empty()
    }

    fn set_stack(&self, stack: ItemStack) {
        self.inventory.set_stack(self.index, stack);
    }

    // NOTE: no `set_stack_prev` override (see `CartographyMapSlot`).

    fn mark_dirty(&self) {
        self.inventory.mark_dirty();
    }
}

pub struct CartographyResultSlot {
    inventory: Arc<dyn Inventory>,
    input_inventory: Arc<dyn Inventory>,
    /// Vanilla `MapItem.onCraftedPostProcess`, applied to a stack taken
    /// through `safe_take` (normal pickup clicks).
    post_process: Option<MapResultPostProcess>,
    index: usize,
    id: AtomicU8,
}

impl CartographyResultSlot {
    pub fn new(
        inventory: Arc<dyn Inventory>,
        input_inventory: Arc<dyn Inventory>,
        index: usize,
        post_process: Option<MapResultPostProcess>,
    ) -> Self {
        Self {
            inventory,
            input_inventory,
            post_process,
            index,
            id: AtomicU8::new(0),
        }
    }
}

impl Slot for CartographyResultSlot {
    fn get_inventory(&self) -> Arc<dyn Inventory> {
        self.inventory.clone()
    }

    fn get_index(&self) -> usize {
        self.index
    }

    fn set_id(&self, id: usize) {
        self.id.store(id as u8, Ordering::Relaxed);
    }

    fn can_insert(&self, _stack: &ItemStack) -> bool {
        false
    }

    fn try_take_stack_range(
        &self,
        min: u8,
        max: u8,
        player: &dyn InventoryPlayer,
    ) -> Option<ItemStack> {
        // Vanilla `CartographyTableMenu`'s result-slot `onTake` runs
        // `carried.getItem().onCraftedBy(carried, player)` - the scale/lock
        // post-processing happens on the taken stack before it reaches the
        // cursor.
        //
        // The trait default is inlined here: calling `Slot::try_take_stack_range`
        // from inside this override would dispatch straight back to it and
        // recurse forever.
        if !self.can_take_items(player) {
            return None;
        }
        if !self.allow_modification(player) && self.get_cloned_stack().item_count > max {
            return None;
        }
        let min = min.min(max);
        let mut taken = self.take_stack(min);
        if taken.is_empty() {
            return None;
        }
        if self.get_cloned_stack().is_empty() {
            self.set_stack_prev(ItemStack::EMPTY.clone(), taken.clone());
        }
        if let Some(post_process) = self.post_process.as_ref() {
            post_process(&mut taken);
        }
        Some(taken)
    }

    fn on_take_item(&self, player: &dyn InventoryPlayer, stack: &ItemStack) {
        player.increment_stat(
            StatisticCategory::Crafted,
            stack.item.id as i32,
            stack.item_count as i32,
        );
        self.input_inventory.remove_stack_specific(0, 1);
        self.input_inventory.remove_stack_specific(1, 1);
        self.mark_dirty();
    }

    fn get_stack(&self) -> ItemStack {
        self.inventory.get_stack(self.index)
    }

    fn get_cloned_stack(&self) -> ItemStack {
        self.inventory.get_stack(self.index)
    }

    fn has_stack(&self) -> bool {
        !self.inventory.get_stack(self.index).is_empty()
    }

    fn set_stack(&self, stack: ItemStack) {
        self.inventory.set_stack(self.index, stack);
    }

    // NOTE: no `set_stack_prev` override (see `CartographyMapSlot`).

    fn mark_dirty(&self) {
        self.inventory.mark_dirty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity_equipment::EntityEquipment;
    use crate::player::player_inventory::PlayerInventory;
    use rocketmc_data::data_component_impl::{EquipmentSlot, MapPostProcessing};
    use rocketmc_data::sound::Sound;
    use rocketmc_protocol::java::client::play::{
        CSetContainerContent, CSetContainerProperty, CSetContainerSlot, CSetCursorItem,
        CSetPlayerInventory, CSetSelectedSlot,
    };
    use std::any::Any;
    use std::sync::Mutex;

    struct DummyPlayer {
        inventory: Arc<PlayerInventory>,
    }

    impl DummyPlayer {
        fn new() -> Self {
            Self {
                inventory: Arc::new(PlayerInventory::new(
                    Arc::new(Mutex::new(EntityEquipment::new())),
                    Arc::new(rustc_hash::FxHashMap::default()),
                )),
            }
        }
    }

    impl InventoryPlayer for DummyPlayer {
        fn as_any(&self) -> &dyn Any {
            self
        }

        fn drop_item(&self, _item: ItemStack, _retain_ownership: bool) {}

        fn is_creative(&self) -> bool {
            false
        }

        fn has_infinite_materials(&self) -> bool {
            false
        }

        fn experience_level(&self) -> i32 {
            0
        }

        fn add_experience_levels(&self, _levels: i32) {}

        fn enchantment_seed(&self) -> i32 {
            0
        }

        fn set_enchantment_seed(&self, _seed: i32) {}

        fn get_inventory(&self) -> Arc<PlayerInventory> {
            self.inventory.clone()
        }

        fn enqueue_inventory_packet(
            &self,
            _packet: &CSetContainerContent,
            _window_type: Option<WindowType>,
        ) {
        }

        fn enqueue_slot_packet(
            &self,
            _packet: &CSetContainerSlot,
            _window_type: Option<WindowType>,
            _total_slots: usize,
        ) {
        }

        fn enqueue_cursor_packet(&self, _packet: &CSetCursorItem) {}

        fn enqueue_property_packet(
            &self,
            _packet: &CSetContainerProperty,
            _window_type: Option<WindowType>,
        ) {
        }

        fn enqueue_slot_set_packet(&self, _packet: &CSetPlayerInventory) {}

        fn enqueue_set_held_item_packet(&self, _packet: &CSetSelectedSlot) {}

        fn enqueue_equipment_change(&self, _slot: &EquipmentSlot, _stack: &ItemStack) {}

        fn award_experience(&self, _amount: i32) {}

        fn increment_stat(&self, _category: StatisticCategory, _stat_id: i32, _amount: i32) {}

        fn play_block_sound(&self, _sound: Sound, _pitch: f32) {}
    }

    fn handler_with_map() -> CartographyTableScreenHandler {
        // A fresh, unlocked, scale-0 map like vanilla `MapItemSavedData`.
        let map_info: MapInfoLookup = Arc::new(|_stack: &ItemStack| {
            Some(CartographyMapInfo {
                locked: false,
                scale: 0,
            })
        });
        CartographyTableScreenHandler::new_with_map_callbacks(
            1,
            &DummyPlayer::new().inventory,
            Some(map_info),
            None,
        )
    }

    fn filled_map_stack() -> ItemStack {
        let mut stack = ItemStack::new(1, &Item::FILLED_MAP);
        stack.set_data_component(MapIdImpl { id: 0 });
        stack
    }

    #[test]
    fn paper_and_map_produce_scale_result() {
        let mut handler = handler_with_map();
        handler.input_inventory.set_stack(0, filled_map_stack());
        handler
            .input_inventory
            .set_stack(1, ItemStack::new(3, &Item::PAPER));

        handler.slots_changed();

        let result = handler.output_inventory.get_stack(0);
        assert!(!result.is_empty(), "map + paper must produce a result");
        assert_eq!(result.item.id, Item::FILLED_MAP.id);
        assert_eq!(result.item_count, 1);
        assert_eq!(
            result
                .get_data_component::<MapPostProcessingImpl>()
                .and_then(|p| p.processing),
            Some(MapPostProcessing::Scale)
        );
    }

    #[test]
    fn glass_pane_produces_lock_result() {
        let mut handler = handler_with_map();
        handler.input_inventory.set_stack(0, filled_map_stack());
        handler
            .input_inventory
            .set_stack(1, ItemStack::new(1, &Item::GLASS_PANE));

        handler.slots_changed();

        let result = handler.output_inventory.get_stack(0);
        assert!(!result.is_empty(), "map + glass pane must produce a result");
        assert_eq!(
            result
                .get_data_component::<MapPostProcessingImpl>()
                .and_then(|p| p.processing),
            Some(MapPostProcessing::Lock)
        );
    }

    #[test]
    fn taking_result_consumes_exactly_one_map_and_one_paper() {
        let player = DummyPlayer::new();
        let mut handler = CartographyTableScreenHandler::new_with_map_callbacks(
            1,
            &player.inventory,
            Some(Arc::new(|_stack: &ItemStack| {
                Some(CartographyMapInfo {
                    locked: false,
                    scale: 0,
                })
            })),
            None,
        );

        handler.input_inventory.set_stack(0, filled_map_stack());
        handler
            .input_inventory
            .set_stack(1, ItemStack::new(2, &Item::PAPER));
        handler.slots_changed();

        // Simulate the pickup click on the result slot: take the whole stack
        // then fire the result slot's `onTake`, exactly like the click handler.
        let result_slot = handler.get_behaviour().slots[2].clone();
        let taken = result_slot
            .try_take_stack_range(1, u8::MAX, &player)
            .expect("result must be takeable");
        result_slot.on_take_item(&player, &taken);

        assert!(!taken.is_empty());
        assert_eq!(taken.item.id, Item::FILLED_MAP.id);
        // One map (of one) and exactly one paper (of two) are consumed, and
        // the paper does not vanish without a result.
        assert!(handler.input_inventory.get_stack(0).is_empty());
        assert_eq!(handler.input_inventory.get_stack(1).item_count, 1);
        assert_eq!(handler.input_inventory.get_stack(1).item.id, Item::PAPER.id);
    }

    #[test]
    fn empty_map_is_not_placeable_in_the_map_slot() {
        // Vanilla `mayPlace`: only stacks with a `map_id` component fit.
        let empty_map = ItemStack::new(1, &Item::MAP);
        assert!(!is_map_item(&empty_map));
        assert!(is_map_item(&filled_map_stack()));
        assert!(is_additional_item(&ItemStack::new(1, &Item::PAPER)));
        assert!(!is_additional_item(&ItemStack::new(1, &Item::COMPASS)));
    }

    #[test]
    fn clicking_paper_into_the_additional_slot_actually_places_it() {
        // Regression: the cartography slots used to override `set_stack_prev`
        // as a no-op, so an item "placed" from the cursor was split off the
        // cursor but never landed in the slot - it just vanished.
        let player = DummyPlayer::new();
        let mut handler = CartographyTableScreenHandler::new_with_map_callbacks(
            1,
            &player.inventory,
            Some(Arc::new(|_stack: &ItemStack| {
                Some(CartographyMapInfo {
                    locked: false,
                    scale: 0,
                })
            })),
            None,
        );

        let additional_slot = handler.get_behaviour().slots[1].clone();
        let paper = ItemStack::new(3, &Item::PAPER);
        let leftover = additional_slot.insert_stack_count_by_player(&player, paper, 3);

        assert!(leftover.is_empty(), "all three paper must fit");
        let placed = additional_slot.get_cloned_stack();
        assert_eq!(placed.item.id, Item::PAPER.id);
        assert_eq!(placed.item_count, 3);
    }
}
