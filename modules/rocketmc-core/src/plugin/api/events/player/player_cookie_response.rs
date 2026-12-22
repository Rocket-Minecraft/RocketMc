use bytes::Bytes;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

use crate::entity::player::Player;

use super::super::player::PlayerEvent;

/// Fires when a client answers a cookie request
/// (vanilla `ServerGamePacketListenerImpl.handleCookieResponse`).
#[cancellable]
#[derive(Event, Clone)]
pub struct PlayerCookieResponseEvent {
    /// The player who answered.
    pub player: Arc<Player>,
    /// The namespaced cookie key.
    pub key: String,
    /// The cookie payload, if the client stored one.
    pub payload: Option<Bytes>,
}

impl PlayerCookieResponseEvent {
    #[must_use]
    pub const fn new(player: Arc<Player>, key: String, payload: Option<Bytes>) -> Self {
        Self {
            player,
            key,
            payload,
            cancelled: false,
        }
    }
}

impl PlayerEvent for PlayerCookieResponseEvent {
    fn get_player(&self) -> &Arc<Player> {
        &self.player
    }
}
