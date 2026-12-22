#[allow(clippy::wildcard_imports)]
use super::*;

use bytes::Bytes;

impl JavaClient {
    pub fn handle_cookie_response(
        &self,
        server: &Arc<Server>,
        player: &Arc<Player>,
        packet: &SPCookieResponse<'_>,
    ) {
        debug!(
            "Received cookie_response[play]: key: \"{}\", payload_length: \"{:?}\"",
            packet.key,
            packet.payload.as_ref().map(|p| p.len())
        );

        let mut event =
            crate::plugin::api::events::player::player_cookie_response::PlayerCookieResponseEvent::new(
                player.clone(),
                packet.key.to_string(),
                packet.payload.as_ref().map(|p| Bytes::copy_from_slice(p)),
            );
        server.plugin_manager.fire_blocking(server, &mut event);
    }
}
