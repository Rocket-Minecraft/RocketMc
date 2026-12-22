#[allow(clippy::wildcard_imports)]
use super::*;

impl JavaClient {
    pub fn handle_command_suggestion(
        &self,
        player: &Arc<Player>,
        packet: &SCommandSuggestion<'_>,
        server: &Arc<Server>,
    ) {
        let Some(cmd) = &packet.command.get(1..) else {
            return;
        };

        let Some((last_word_start, _)) = cmd.char_indices().rfind(|(_, c)| c.is_whitespace())
        else {
            return;
        };

        let mut suggestions = server
            .command_dispatcher
            .load()
            .suggest(cmd, &player.get_command_source(server));

        // `TabCompleteEvent`: plugins can edit the suggested texts or cancel (no suggestions).
        // Existing tooltips are kept for texts that survive; added texts have none. Only fired
        // when a handler is registered.
        if server
            .plugin_manager
            .has_handlers::<crate::plugin::api::events::server::tab_complete::TabCompleteEvent>()
        {
            let mut event = crate::plugin::api::events::server::tab_complete::TabCompleteEvent::new(
                packet.command.to_string(),
                suggestions.iter().map(|s| s.suggestion.clone()).collect(),
            );
            server.plugin_manager.fire_blocking(server, &mut event);
            if event.cancelled {
                suggestions.clear();
            } else {
                let mut old = std::mem::take(&mut suggestions);
                for text in event.completions {
                    let tooltip = old
                        .iter_mut()
                        .find(|s| s.suggestion == text)
                        .and_then(|s| s.tooltip.take());
                    suggestions.push(
                        rocketmc_protocol::java::client::play::CommandSuggestion::new(
                            text, tooltip,
                        ),
                    );
                }
            }
        }

        let response = CCommandSuggestions::new(
            packet.id,
            ((last_word_start + 2) as i32).into(),
            ((cmd.len() - last_word_start - 1) as i32).into(),
            suggestions.into(),
        );

        player.try_send_client_packet(&response);
    }
}
