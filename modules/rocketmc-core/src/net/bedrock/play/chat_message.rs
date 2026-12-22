#[allow(clippy::wildcard_imports)]
use super::*;

impl BedrockClient {
    pub async fn handle_chat_message(
        &self,
        server: &Arc<Server>,
        player: &Arc<Player>,
        packet: SText<'_>,
    ) {
        player.update_last_action_time();
        if player.check_chat_spam(server, crate::entity::player::SpamType::Chat) {
            return;
        }
        let gameprofile = &player.gameprofile;

        let Some(async_chat) =
            crate::net::fire_async_player_chat(server, player, &packet.message).await
        else {
            return;
        };
        let format_override = async_chat.format_override;

        send_cancellable! {{
            server;
            PlayerChatEvent::new(player.clone(), async_chat.message, vec![], None);

            'after: {
                info!("<chat> {}: {}", gameprofile.name, event.message);

                let config = &server.advanced_config;

                let message = match seasonal_events::modify_chat_message(&event.message, config) {
                    Some(m) => m,
                    None => event.message.clone(),
                };

                let decorated_message = format_override.unwrap_or_else(|| {
                    TextComponent::chat_decorated(
                        &config.chat.format,
                        &gameprofile.name,
                        &message,
                    )
                });

                let je_packet = CSystemChatMessage::new(&decorated_message, false);
                let be_packet = SText::chat_with_xuid(
                    message,
                    gameprofile.name.clone(),
                    packet.xuid.into_owned(),
                    packet.filtered_message.map(std::borrow::Cow::into_owned),
                );

                // Bedrock chat is not signed like Java chat. Keep its normal
                // chat rendering, but deliver it to players in every dimension.
                for world in server.worlds.load().iter() {
                    world.broadcast_editioned(&je_packet, &be_packet);
                }
            }
        }}
    }
}
