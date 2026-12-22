//! Boss bar helpers (Bukkit `Bukkit.createBossBar`).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::bossbar;
//! // Shows a bar to every player that drains over 30 seconds, then disappears.
//! bossbar::show_timed(server.get_all_players(), "&cEvent ends soon", BossBarColor::Red, 30);
//! ```

use crate::{
    Player,
    boss_bar::{BossBar, BossBarColor, BossBarDivision},
    messages::colorize,
    tasks::{self, TaskHandle},
};

/// Creates a boss bar with a legacy-coloured title and solid (undivided) segments.
#[must_use]
pub fn create(title: &str, color: BossBarColor) -> BossBar {
    BossBar::new(colorize(title), color, BossBarDivision::NoDivision)
}

/// Creates a bar, adds `players` (consumed), and drains it from full to empty over
/// `seconds` before removing it from everyone.
pub fn show_timed(
    players: Vec<Player>,
    title: &str,
    color: BossBarColor,
    seconds: u32,
) -> TaskHandle {
    let bar = create(title, color);
    for player in players {
        bar.add_player(player);
    }
    bar.set_health(1.0);
    let total = seconds.max(1) as f32;
    let bar = std::sync::Arc::new(SendBar(bar));
    let tick_bar = bar.clone();
    tasks::run_countdown(
        seconds.max(1),
        move |_server, left| wit_bindgen::block_on(tick_bar.0.set_health(left as f32 / total)),
        move |_server| wit_bindgen::block_on(bar.0.remove_all()),
    )
}

/// Wasm plugins run single-threaded, so the handle can safely cross the
/// `Send + Sync` bound that scheduled closures require.
struct SendBar(BossBar);
// SAFETY: plugin components are single-threaded (no shared-memory threads).
unsafe impl Send for SendBar {}
// SAFETY: see above.
unsafe impl Sync for SendBar {}
