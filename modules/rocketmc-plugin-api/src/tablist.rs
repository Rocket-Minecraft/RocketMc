//! Tab-list and below-name helpers.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::tablist::{PlayerTabListExt, ServerTabListExt, BelowName};
//!
//! server.set_tab_header_footer_all("&6My Server", "&7play.example.com");
//! player.set_tab_name("&c[Admin] &f");          // shown in the player list
//! static HEALTH: BelowName = BelowName::new("health");
//! HEALTH.show(&viewer, "&c❤");
//! HEALTH.set_value(&viewer, &target.get_name(), 20);
//! ```

use crate::{
    Player, Server,
    messages::{colorize, translate_color_codes},
    wit::rocketmc::plugin::scoreboard::{DisplaySlot, NumberFormat, RenderType},
};

/// Tab-list helpers for a single player.
pub trait PlayerTabListExt {
    /// Sets this player's tab header and footer (`&` colour codes allowed; use `\n` for new lines).
    fn set_tab_header_footer(&self, header: &str, footer: &str);
    /// Sets the name shown in the tab list (`&` colour codes allowed).
    fn set_tab_name(&self, name: &str);
    /// Restores the default tab-list name.
    fn reset_tab_name(&self);
    /// Shows or hides the player in everyone's tab list.
    fn set_tab_listed(&self, listed: bool);
}

impl PlayerTabListExt for Player {
    fn set_tab_header_footer(&self, header: &str, footer: &str) {
        self.set_tab_list_header_footer(colorize(header), colorize(footer));
    }

    fn set_tab_name(&self, name: &str) {
        self.set_tab_list_name(Some(colorize(name)));
    }

    fn reset_tab_name(&self) {
        self.set_tab_list_name(None);
    }

    fn set_tab_listed(&self, listed: bool) {
        self.set_tab_list_listed(listed);
    }
}

/// Tab-list helpers for the whole server.
pub trait ServerTabListExt {
    /// Sets the tab header/footer for every online player.
    fn set_tab_header_footer_all(&self, header: &str, footer: &str);
}

impl ServerTabListExt for Server {
    fn set_tab_header_footer_all(&self, header: &str, footer: &str) {
        self.broadcast_tab_list_header_footer(colorize(header), colorize(footer));
    }
}

/// A "below name" objective (the label under every player's name tag),
/// configured per viewing player. Java players only.
pub struct BelowName {
    objective: &'static str,
}

impl BelowName {
    /// Creates a handle. `objective` must be a unique id (≤ 16 chars).
    #[must_use]
    pub const fn new(objective: &'static str) -> Self {
        Self { objective }
    }

    /// Shows the objective to `viewer` with the given label (`&` codes allowed).
    /// Returns `false` for non-Java players.
    pub fn show(&self, viewer: &Player, label: &str) -> bool {
        let Some(java) = viewer.as_java() else {
            return false;
        };
        let scoreboard = java.get_scoreboard();
        scoreboard.add_objective(
            self.objective,
            colorize(label),
            RenderType::Integer,
            Some(NumberFormat::Blank),
        );
        scoreboard.set_display_slot(DisplaySlot::BelowName, self.objective);
        true
    }

    /// Sets the number shown under `target_name`'s name tag for `viewer`.
    pub fn set_value(&self, viewer: &Player, target_name: &str, value: i32) {
        if let Some(java) = viewer.as_java() {
            java.get_scoreboard().update_score(
                target_name,
                self.objective,
                value,
                Some(NumberFormat::Blank),
            );
        }
    }

    /// Removes the objective from `viewer`.
    pub fn hide(&self, viewer: &Player) {
        if let Some(java) = viewer.as_java() {
            let scoreboard = java.get_scoreboard();
            scoreboard.clear_display_slot(DisplaySlot::BelowName);
            scoreboard.remove_objective(self.objective);
        }
    }
}

/// Translates `&` colour codes to `§` for APIs that need a raw string.
#[must_use]
pub fn legacy(text: &str) -> String {
    translate_color_codes(text, '&')
}
