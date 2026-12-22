#[allow(clippy::wildcard_imports)]
use super::*;
use crate::block::entities::crafter::CrafterBlockEntity;
use rocketmc_data::screen::WindowType;
use rocketmc_inventory::generic_container_screen_handler::GenericContainerScreenHandler;
use rocketmc_protocol::java::server::play::SContainerSlotStateChanged;

impl JavaClient {
    /// Vanilla `ServerGamePacketListenerImpl.handleContainerSlotStateChanged`:
    /// while a non-spectator has a crafter open, the client asks to enable or
    /// disable one of its empty grid slots.
    pub fn handle_container_slot_state_changed(
        &self,
        player: &Player,
        packet: &SContainerSlotStateChanged,
    ) {
        debug!(
            "Player {} container {} slot {} state changed to {}",
            player.gameprofile.name, packet.container_id.0, packet.slot_id.0, packet.new_state
        );
        if player.is_spectator() {
            return;
        }

        let screen_handler_lock = player
            .current_screen_handler
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let mut screen_handler = screen_handler_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        if i32::from(screen_handler.sync_id()) != packet.container_id.0
            || screen_handler.window_type() != Some(WindowType::Crafter3x3)
        {
            return;
        }

        let Ok(slot) = usize::try_from(packet.slot_id.0) else {
            return;
        };

        let changed = {
            let Some(handler) = screen_handler
                .as_any()
                .downcast_ref::<GenericContainerScreenHandler>()
            else {
                return;
            };
            let Some(crafter) = handler
                .inventory
                .as_any()
                .downcast_ref::<CrafterBlockEntity>()
            else {
                return;
            };
            // Vanilla `CrafterBlockEntity.setSlotState` ignores slots that
            // hold an item or are out of range.
            crafter.set_slot_state(slot, packet.new_state);
            true
        };

        if changed {
            screen_handler.sync_state();
        }
    }
}
