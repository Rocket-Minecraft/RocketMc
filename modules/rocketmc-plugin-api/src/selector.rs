//! Command target resolution: names, partial names and `@a` / `@s` / `@r` / `@p` / `*`.
//!
//! ```rust,ignore
//! for target in selector::resolve(&server, Some(&sender), args.get(0).unwrap_or("@s")) {
//!     target.heal();
//! }
//! ```

use crate::{Player, Server, bukkit::ServerBukkitExt};
use std::time::{SystemTime, UNIX_EPOCH};

fn seed_from_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

/// Resolves `arg` to online players.
///
/// * `@a` / `*` all players, `@s` the sender, `@r` one random player,
///   `@p` the nearest *other* player to the sender in the same world,
/// * anything else is a (partial) player name.
pub fn resolve(server: &Server, sender: Option<&Player>, arg: &str) -> Vec<Player> {
    match arg.trim().to_lowercase().as_str() {
        "@a" | "*" => server.get_all_players(),
        "@s" | "@self" | "@me" => sender
            .and_then(|p| server.get_player_by_uuid(p.get_id()))
            .into_iter()
            .collect(),
        "@r" => {
            let mut players = server.get_all_players();
            if players.is_empty() {
                return players;
            }
            let index = (seed_from_time() % players.len() as u64) as usize;
            vec![players.swap_remove(index)]
        }
        "@p" => nearest_other(server, sender).into_iter().collect(),
        other => server.match_players(other),
    }
}

fn nearest_other(server: &Server, sender: Option<&Player>) -> Option<Player> {
    let sender = sender?;
    let (sx, sy, sz) = sender.get_position();
    let world = sender.get_world().get_name();
    let my_id = sender.get_id();
    server
        .get_all_players()
        .into_iter()
        .filter(|p| {
            let id = p.get_id();
            (id.high, id.low) != (my_id.high, my_id.low) && p.get_world().get_name() == world
        })
        .map(|p| {
            let (x, y, z) = p.get_position();
            let d = (x - sx).powi(2) + (y - sy).powi(2) + (z - sz).powi(2);
            (d, p)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, p)| p)
}

/// Tab-completion candidates: selectors plus player names starting with `partial`.
#[must_use]
pub fn complete(server: &Server, partial: &str) -> Vec<String> {
    let needle = partial.to_lowercase();
    let mut out: Vec<String> = ["@a", "@s", "@r", "@p"]
        .iter()
        .filter(|s| s.starts_with(&needle))
        .map(|s| (*s).to_string())
        .collect();
    out.extend(
        server
            .online_player_names()
            .into_iter()
            .filter(|n| n.to_lowercase().starts_with(&needle)),
    );
    out
}
