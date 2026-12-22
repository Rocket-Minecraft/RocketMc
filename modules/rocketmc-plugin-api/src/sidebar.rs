//! Per-player sidebar scoreboards (Bukkit `Scoreboard` + `Objective` sidebar).
//!
//! Works for Java players; Bedrock players are skipped (`show` returns `false`).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::sidebar::Sidebar;
//!
//! static SIDEBAR: Sidebar = Sidebar::new("lobby");
//! SIDEBAR.show(&player, "&6&lMy Server", &["&7Welcome", "", "&eCoins: &f120"]);
//! SIDEBAR.hide(&player);
//! ```
//!
//! Vanilla shows at most 15 lines. Lines are listed top to bottom; identical
//! or empty lines are made unique with invisible colour resets.

use crate::{
    Player,
    messages::{colorize, translate_color_codes},
    wit::rocketmc::plugin::scoreboard::{DisplaySlot, NumberFormat, RenderType},
};
use std::{collections::HashMap, sync::Mutex};

const MAX_LINES: usize = 15;

static LINES: Mutex<Option<HashMap<(String, u64, u64), Vec<String>>>> = Mutex::new(None);

fn with_lines<R>(f: impl FnOnce(&mut HashMap<(String, u64, u64), Vec<String>>) -> R) -> R {
    let mut guard = LINES.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(HashMap::new))
}

/// Makes every line unique (the scoreboard keys scores by line text).
fn uniquify(lines: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    for line in lines.iter().take(MAX_LINES) {
        let mut text = translate_color_codes(line, '&');
        while out.contains(&text) {
            text.push_str("\u{a7}r");
        }
        out.push(text);
    }
    out
}

/// A named sidebar objective that can be shown to any number of players.
pub struct Sidebar {
    objective: &'static str,
}

impl Sidebar {
    /// Creates a sidebar handle. `objective` must be a unique id (≤ 16 chars).
    #[must_use]
    pub const fn new(objective: &'static str) -> Self {
        Self { objective }
    }

    /// Shows or updates the sidebar for a player.
    ///
    /// Returns `false` for non-Java players.
    pub fn show(&self, player: &Player, title: &str, lines: &[&str]) -> bool {
        let Some(java) = player.as_java() else {
            return false;
        };
        let scoreboard = java.get_scoreboard();
        let id = player.get_id();
        let key = (self.objective.to_string(), id.high, id.low);
        let new_lines = uniquify(lines);

        let previous = with_lines(|map| map.get(&key).cloned());
        if previous.is_none() {
            scoreboard.add_objective(
                self.objective,
                colorize(title),
                RenderType::Integer,
                Some(NumberFormat::Blank),
            );
            scoreboard.set_display_slot(DisplaySlot::Sidebar, self.objective);
        } else {
            scoreboard.update_objective(
                self.objective,
                colorize(title),
                RenderType::Integer,
                Some(NumberFormat::Blank),
            );
        }

        if let Some(previous) = previous {
            for old in previous.iter().filter(|old| !new_lines.contains(old)) {
                scoreboard.remove_score(old, self.objective);
            }
        }
        let count = new_lines.len() as i32;
        for (index, line) in new_lines.iter().enumerate() {
            scoreboard.update_score(
                line,
                self.objective,
                count - index as i32,
                Some(NumberFormat::Blank),
            );
        }
        with_lines(|map| {
            map.insert(key, new_lines);
        });
        true
    }

    /// Removes the sidebar from a player.
    pub fn hide(&self, player: &Player) {
        let id = player.get_id();
        let key = (self.objective.to_string(), id.high, id.low);
        let existed = with_lines(|map| map.remove(&key).is_some());
        if !existed {
            return;
        }
        if let Some(java) = player.as_java() {
            let scoreboard = java.get_scoreboard();
            scoreboard.clear_display_slot(DisplaySlot::Sidebar);
            scoreboard.remove_objective(self.objective);
        }
    }

    /// Forgets cached state for a player who left (call from a leave handler).
    pub fn forget(&self, player: &Player) {
        let id = player.get_id();
        let key = (self.objective.to_string(), id.high, id.low);
        with_lines(|map| {
            map.remove(&key);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_lines_become_unique() {
        let lines = uniquify(&["", "", "a", "a", "a"]);
        let mut sorted = lines.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), lines.len());
    }

    #[test]
    fn caps_at_fifteen_lines() {
        let many: Vec<String> = (0..30).map(|i| i.to_string()).collect();
        let refs: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(uniquify(&refs).len(), MAX_LINES);
    }
}
