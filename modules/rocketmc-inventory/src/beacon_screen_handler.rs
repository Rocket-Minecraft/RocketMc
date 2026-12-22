use std::{any::Any, sync::Arc};

use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::screen::WindowType;
use rocketmc_data::tag::{Item as ItemTag, Taggable};

use crate::inventory::Inventory;
use crate::player::player_inventory::PlayerInventory;
use crate::screen_handler::{
    InventoryPlayer, ScreenHandler, ScreenHandlerBehaviour, ScreenProperty,
};
use crate::slot::{NormalSlot, Slot};
use crate::window_property::PropertyDelegate;

/// The beacon payment slot.
///
/// Vanilla `BeaconMenu.PaymentSlot`: only accepts items in the
/// `#minecraft:beacon_payment_items` tag (iron/gold/emerald/diamond/netherite
/// ingots) and holds at most a single item.
struct BeaconPaymentSlot(NormalSlot);

impl BeaconPaymentSlot {
    fn new(inventory: Arc<dyn Inventory>) -> Self {
        Self(NormalSlot::new(inventory, 0))
    }
}

impl Slot for BeaconPaymentSlot {
    fn get_inventory(&self) -> Arc<dyn Inventory> {
        self.0.get_inventory()
    }

    fn get_index(&self) -> usize {
        self.0.get_index()
    }

    fn set_id(&self, id: usize) {
        self.0.set_id(id);
    }

    fn can_insert(&self, stack: &ItemStack) -> bool {
        stack.item.has_tag(&ItemTag::MINECRAFT_BEACON_PAYMENT_ITEMS)
    }

    fn get_max_item_count(&self) -> u8 {
        1
    }

    fn mark_dirty(&self) {
        self.0.mark_dirty();
    }
}

/// Creates a beacon container screen handler.
///
/// Beacons feature a single payment slot and a specialized UI for selecting status effects.
pub fn create_beacon_handler(
    sync_id: u8,
    player_inventory: &Arc<PlayerInventory>,
    inventory: Arc<dyn Inventory>,
    property_delegate: &Arc<dyn PropertyDelegate>,
) -> BeaconScreenHandler {
    BeaconScreenHandler::new(sync_id, player_inventory, inventory, property_delegate)
}

/// Screen handler specifically for Beacon blocks.
pub struct BeaconScreenHandler {
    /// The beacon's inventory (contains exactly 1 slot for payment).
    pub inventory: Arc<dyn Inventory>,
    /// Core screen handler behavior (slots, sync ID, listeners).
    behaviour: ScreenHandlerBehaviour,
}

impl BeaconScreenHandler {
    /// Creates a new beacon screen handler.
    fn new(
        sync_id: u8,
        player_inventory: &Arc<PlayerInventory>,
        inventory: Arc<dyn Inventory>,
        property_delegate: &Arc<dyn PropertyDelegate>,
    ) -> Self {
        let mut handler = Self {
            inventory,
            behaviour: ScreenHandlerBehaviour::new(sync_id, Some(WindowType::Beacon)),
        };

        handler.inventory.on_open();

        // Add the single payment slot for the beacon (slot 0)
        handler.add_slot(Arc::new(BeaconPaymentSlot::new(handler.inventory.clone())));

        // Add the player's inventory slots (27 slots + 9 hotbar)
        let player_inventory_arc: Arc<dyn Inventory> = player_inventory.clone();
        handler.add_player_slots(&player_inventory_arc);

        // Vanilla `BeaconMenu` tracks three data slots: `DATA_LEVELS` (0),
        // `DATA_PRIMARY` (1) and `DATA_SECONDARY` (2). Without them a vanilla
        // client sees beacon level 0, greys out every effect button and
        // cannot select effects at all.
        for i in 0..Self::DATA_PROPERTY_COUNT {
            handler.add_property(ScreenProperty::new(property_delegate.clone(), i));
        }

        handler
    }

    /// Number of container data properties synced by the vanilla beacon menu.
    const DATA_PROPERTY_COUNT: u8 = 3;
}

impl ScreenHandler for BeaconScreenHandler {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn get_behaviour(&self) -> &ScreenHandlerBehaviour {
        &self.behaviour
    }

    fn get_behaviour_mut(&mut self) -> &mut ScreenHandlerBehaviour {
        &mut self.behaviour
    }

    fn on_closed(&mut self, player: &dyn InventoryPlayer) {
        self.default_on_closed(player);
        self.inventory.on_close();
    }

    /// Quick move logic specifically for the beacon UI.
    ///
    /// - From beacon payment slot (0): Move to player inventory
    /// - From player inventory (1+): Move to beacon payment slot
    fn quick_move(&mut self, player: &dyn InventoryPlayer, slot_index: i32) -> ItemStack {
        let mut stack_left = ItemStack::EMPTY.clone();
        let slot = self.get_behaviour().slots[slot_index as usize].clone();

        if slot.has_stack() {
            let mut slot_stack = slot.get_stack();
            stack_left = slot_stack.clone();

            if slot_index == 0 {
                // Move from the single beacon slot to the player inventory (slots 1 to end)
                if !self.insert_item(
                    player,
                    &mut slot_stack,
                    1,
                    self.get_behaviour().slots.len() as i32,
                    true,
                ) {
                    return ItemStack::EMPTY.clone();
                }
            } else {
                // Move from player inventory into the beacon payment slot (slot 0)
                if !self.insert_item(player, &mut slot_stack, 0, 1, false) {
                    return ItemStack::EMPTY.clone();
                }
            }

            if slot_stack.is_empty() {
                slot.set_stack(ItemStack::EMPTY.clone());
            } else {
                slot.set_stack(slot_stack);
            }
        }

        stack_left
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::SimpleInventory;

    fn player_inventory() -> Arc<PlayerInventory> {
        use crate::entity_equipment::EntityEquipment;
        Arc::new(PlayerInventory::new(
            Arc::new(std::sync::Mutex::new(EntityEquipment::new())),
            Arc::new(rustc_hash::FxHashMap::default()),
        ))
    }

    #[test]
    fn payment_slot_rejects_non_payment_items() {
        let inventory: Arc<dyn Inventory> = Arc::new(SimpleInventory::new(1));
        let slot = BeaconPaymentSlot::new(inventory);

        assert!(slot.can_insert(&ItemStack::new(1, &rocketmc_data::item::Item::IRON_INGOT)));
        assert!(slot.can_insert(&ItemStack::new(1, &rocketmc_data::item::Item::DIAMOND)));
        assert!(!slot.can_insert(&ItemStack::new(1, &rocketmc_data::item::Item::DIRT)));
        assert!(!slot.can_insert(&ItemStack::new(1, &rocketmc_data::item::Item::IRON_ORE)));
        assert_eq!(slot.get_max_item_count(), 1);
    }

    #[test]
    fn payment_slot_uses_payment_slot_not_normal_slot() {
        let inventory: Arc<dyn Inventory> = Arc::new(SimpleInventory::new(1));
        let slot = BeaconPaymentSlot::new(inventory);
        // 64 dirt must not be insertable in more than a single count even
        // though dirt is rejected anyway; check a payment item instead.
        let stack = ItemStack::new(64, &rocketmc_data::item::Item::IRON_INGOT);
        assert!(slot.can_insert(&stack));
        assert_eq!(slot.get_max_item_count_for_stack(&stack), 1);
    }

    struct FixedDelegate;

    impl PropertyDelegate for FixedDelegate {
        fn get_property(&self, index: i32) -> i32 {
            match index {
                0 => 3,
                1 => 2,
                2 => 12,
                _ => 0,
            }
        }
        fn set_property(&self, _index: i32, _value: i32) {}
        fn get_properties_size(&self) -> i32 {
            3
        }
    }

    #[test]
    fn handler_registers_all_three_data_properties() {
        let inventory: Arc<dyn Inventory> = Arc::new(SimpleInventory::new(1));
        let delegate: Arc<dyn PropertyDelegate> = Arc::new(FixedDelegate);
        let handler = BeaconScreenHandler::new(1, &player_inventory(), inventory, &delegate);
        let behaviour = handler.get_behaviour();
        assert_eq!(behaviour.properties.len(), 3);
        assert_eq!(behaviour.properties[0].get(), 3);
        assert_eq!(behaviour.properties[1].get(), 2);
        assert_eq!(behaviour.properties[2].get(), 12);
    }
}
