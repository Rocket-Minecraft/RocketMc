#[allow(clippy::wildcard_imports)]
use super::*;

impl JavaClient {
    pub fn handle_confirm_teleport(&self, player: &Player, confirm_teleport: &SConfirmTeleport) {
        enum TeleportResult {
            Success,
            WrongId,
            NotTeleporting,
        }

        let result = {
            let mut awaiting_teleport = player
                .awaiting_teleport
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some((id, position)) = awaiting_teleport.as_ref() {
                if id == &confirm_teleport.teleport_id {
                    // We should set the position now to what we requested in the teleport packet.
                    // This may fix issues when the client sends the position while being teleported.
                    player.get_entity().set_pos(*position);
                    *awaiting_teleport = None;
                    TeleportResult::Success
                } else {
                    TeleportResult::WrongId
                }
            } else {
                TeleportResult::NotTeleporting
            }
        };

        // Vanilla `handleAcceptTeleportPacket` only reacts to the newest teleport id and
        // silently ignores the rest. Two teleports can land within one round trip (an end
        // gateway right after an ender pearl, a rejected move, `/tp`), and the client then
        // still confirms the older id. Kicking for that threw players out of the server.
        match result {
            TeleportResult::Success => {}
            TeleportResult::WrongId => {
                tracing::debug!(
                    "Ignoring confirmation of a superseded teleport id {:?}",
                    confirm_teleport.teleport_id
                );
            }
            TeleportResult::NotTeleporting => {
                tracing::debug!(
                    "Ignoring teleport confirmation {:?}, none is pending",
                    confirm_teleport.teleport_id
                );
            }
        }
    }
}
