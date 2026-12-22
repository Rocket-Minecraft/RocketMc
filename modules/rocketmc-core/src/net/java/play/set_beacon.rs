#[allow(clippy::wildcard_imports)]
use super::*;
use crate::block::entities::beacon::BeaconBlockEntity;
use rocketmc_inventory::Inventory;
use rocketmc_inventory::beacon_screen_handler::BeaconScreenHandler;
use rocketmc_protocol::java::server::play::SSetBeacon;

impl JavaClient {
    pub fn handle_set_beacon(&self, player: &Arc<Player>, packet: &SSetBeacon) {
        {
            let screen_handler_lock = player
                .current_screen_handler
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            let mut screen_handler = screen_handler_lock
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            let Some(beacon_handler) = screen_handler
                .as_any_mut()
                .downcast_mut::<BeaconScreenHandler>()
            else {
                debug!(
                    "Player {} interacted with invalid menu (expected beacon)",
                    player.gameprofile.name
                );
                return;
            };

            let Some(beacon_entity) = beacon_handler
                .inventory
                .as_any()
                .downcast_ref::<BeaconBlockEntity>()
            else {
                return;
            };

            // Check if payment slot has an item
            if beacon_entity
                .payment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
            {
                return;
            }

            // Vanilla `BeaconMenu.updateEffects`: unknown effects are filtered
            // to "none"; no level check and no disconnect. Also plays the
            // `BEACON_POWER_SELECT` sound.
            beacon_entity.select_effects(
                &player.world(),
                packet.primary_effect.map(|v| v.0),
                packet.secondary_effect.map(|v| v.0),
            );

            // Remove 1 item from payment slot
            beacon_entity.remove_stack_specific(0, 1);
            beacon_entity.mark_dirty();

            screen_handler.sync_state();
        }
    }
}
