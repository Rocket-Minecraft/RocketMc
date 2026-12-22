//! Bukkit-style convenience helpers for [`Player`] and [`Server`].
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::bukkit::{PlayerBukkitExt, ServerBukkitExt};
//!
//! player.send_message("&aWelcome back, &e{name}!");
//! player.send_title("&6Hello", "&7have fun", 10, 60, 10);
//! player.send_action_bar("&cLow health");
//! server.broadcast_message("&e[Server] &fRestart in 5 minutes");
//! for p in server.match_players("ste") { p.heal(); }
//! ```

use crate::{
    Entity, ItemStack, Player, Server,
    messages::colorize,
    text::TextComponent,
    wit::rocketmc::plugin::sounds::{Sound, SoundCategory},
};

/// Number of main inventory slots (hotbar + storage) scanned by
/// [`PlayerBukkitExt::give_item`].
const MAIN_SLOTS: usize = 36;

/// Bukkit-like conveniences on top of the raw [`Player`] resource.
pub trait PlayerBukkitExt {
    /// Sends a chat message. `&` colour codes (`&a`, `&l`, ...) are translated.
    fn send_message(&self, message: &str);

    /// Sends an already-built [`TextComponent`] as a chat message.
    fn send_component(&self, message: TextComponent);

    /// Shows a title and subtitle (`&` colour codes allowed) with fade timings in ticks.
    fn send_title(&self, title: &str, subtitle: &str, fade_in: i32, stay: i32, fade_out: i32);

    /// Shows an action bar message (`&` colour codes allowed).
    fn send_action_bar(&self, message: &str);

    /// Plays a sound to this player at their location in the `Master` category.
    fn play_sound_simple(&self, sound: Sound, volume: f32, pitch: f32);

    /// Restores health to the maximum.
    fn heal(&self);

    /// Sets the food level to the maximum (20).
    fn feed(&self);

    /// Puts `item` into the first empty main inventory slot (hotbar first).
    ///
    /// # Errors
    /// Returns the item back if the main inventory has no free slot, so the
    /// caller can drop it or tell the player.
    fn give_item(&self, item: ItemStack) -> Result<(), ItemStack>;

    /// Returns the number of items with the given registry key (e.g. `minecraft:diamond`)
    /// in the player's inventory.
    fn count_item(&self, item_key: &str) -> u32;

    /// Returns `true` if the player holds at least `amount` of the item.
    fn has_item(&self, item_key: &str, amount: u32) -> bool;
}

impl PlayerBukkitExt for Player {
    fn send_message(&self, message: &str) {
        self.send_system_message(colorize(message), false);
    }

    fn send_component(&self, message: TextComponent) {
        self.send_system_message(message, false);
    }

    fn send_title(&self, title: &str, subtitle: &str, fade_in: i32, stay: i32, fade_out: i32) {
        self.send_title_animation(fade_in, stay, fade_out);
        self.show_subtitle(colorize(subtitle));
        self.show_title(colorize(title));
    }

    fn send_action_bar(&self, message: &str) {
        self.show_actionbar(colorize(message));
    }

    fn play_sound_simple(&self, sound: Sound, volume: f32, pitch: f32) {
        self.play_sound(sound, SoundCategory::Master, volume, pitch);
    }

    fn heal(&self) {
        self.set_health(self.get_max_health());
    }

    fn feed(&self) {
        self.set_food_level(20);
    }

    fn give_item(&self, item: ItemStack) -> Result<(), ItemStack> {
        let inventory = self.get_inventory().as_inventory();
        let size = (inventory.get_size() as usize).min(MAIN_SLOTS);
        for slot in 0..size {
            let slot = slot as u32;
            if inventory.get_item(slot).is_none() {
                inventory.set_item(slot, Some(item));
                return Ok(());
            }
        }
        Err(item)
    }

    fn count_item(&self, item_key: &str) -> u32 {
        self.get_inventory().as_inventory().count_item(item_key)
    }

    fn has_item(&self, item_key: &str, amount: u32) -> bool {
        self.count_item(item_key) >= amount
    }
}

/// Bukkit-like conveniences on top of the raw [`Server`] resource.
pub trait ServerBukkitExt {
    /// Sends a chat message to every online player (`&` colour codes allowed).
    fn broadcast_message(&self, message: &str);

    /// Names of all online players.
    fn online_player_names(&self) -> Vec<String>;

    /// Finds online players by name, case-insensitively.
    ///
    /// An exact match wins and is returned alone; otherwise every player whose
    /// name starts with `partial` is returned (Bukkit's `matchPlayer`).
    fn match_players(&self, partial: &str) -> Vec<Player>;
}

impl ServerBukkitExt for Server {
    fn broadcast_message(&self, message: &str) {
        for player in self.get_all_players() {
            player.send_system_message(colorize(message), false);
        }
    }

    fn online_player_names(&self) -> Vec<String> {
        self.get_all_players()
            .iter()
            .map(Player::get_name)
            .collect()
    }

    fn match_players(&self, partial: &str) -> Vec<Player> {
        let needle = partial.to_lowercase();
        let players = self.get_all_players();
        if let Some(index) = players
            .iter()
            .position(|p| p.get_name().to_lowercase() == needle)
        {
            return players.into_iter().nth(index).into_iter().collect();
        }
        players
            .into_iter()
            .filter(|p| p.get_name().to_lowercase().starts_with(&needle))
            .collect()
    }
}

/// More Bukkit-style [`Player`] helpers (`teleport(Entity)`, `resetPlayerState`, ...).
pub trait PlayerBukkitExtra {
    /// Sends several chat lines (`&` colour codes allowed).
    fn send_messages(&self, lines: &[&str]);

    /// Sends a `{placeholder}` template (see [`crate::messages::render`]) as chat.
    fn send_template(&self, template: &str, vars: &[(&str, &str)]);

    /// Teleports to another player's world, position and rotation.
    fn teleport_to_player(&self, target: &Player);

    /// Heals, feeds, clears potion effects and drops the freeze/fire state
    /// (a quick "reset" used by arenas and `/heal`-style commands).
    fn reset_state(&self);

    /// Empties the main inventory, armor and off-hand.
    fn clear_inventory(&self);

    /// Current health as a fraction of max health, `0.0..=1.0`.
    fn health_fraction(&self) -> f32;

    /// Squared distance to `other` in blocks, or `None` across worlds.
    fn distance_squared(&self, other: &Player) -> Option<f64>;

    /// Distance to `other` in blocks, or `None` across worlds.
    fn distance(&self, other: &Player) -> Option<f64>;
}

impl PlayerBukkitExtra for Player {
    fn send_messages(&self, lines: &[&str]) {
        for line in lines {
            self.send_system_message(colorize(line), false);
        }
    }

    fn send_template(&self, template: &str, vars: &[(&str, &str)]) {
        self.send_system_message(crate::messages::message(template, vars), false);
    }

    fn teleport_to_player(&self, target: &Player) {
        self.teleport_world(
            target.get_world(),
            target.get_position(),
            Some(target.get_yaw()),
            Some(target.get_pitch()),
        );
    }

    fn reset_state(&self) {
        self.set_health(self.get_max_health());
        self.set_food_level(20);
        self.clear_effects();
        self.set_freeze_ticks(0);
    }

    fn clear_inventory(&self) {
        self.get_inventory().clear_all();
    }

    fn health_fraction(&self) -> f32 {
        let max = self.get_max_health();
        if max <= 0.0 {
            0.0
        } else {
            (self.get_health() / max).clamp(0.0, 1.0)
        }
    }

    fn distance_squared(&self, other: &Player) -> Option<f64> {
        if self.get_world().get_name() != other.get_world().get_name() {
            return None;
        }
        let (ax, ay, az) = self.get_position();
        let (bx, by, bz) = other.get_position();
        Some((ax - bx).powi(2) + (ay - by).powi(2) + (az - bz).powi(2))
    }

    fn distance(&self, other: &Player) -> Option<f64> {
        self.distance_squared(other).map(f64::sqrt)
    }
}

/// More Bukkit-style [`Server`] helpers (`broadcast(msg, permission)`, `getNearbyPlayers`, ...).
pub trait ServerBukkitExtra {
    /// Sends a message only to players holding `permission`; returns how many received it.
    fn broadcast_permission(&self, message: &str, permission: &str) -> usize;

    /// Shows a title to every online player.
    fn broadcast_title(&self, title: &str, subtitle: &str, fade_in: i32, stay: i32, fade_out: i32);

    /// Shows an action-bar message to every online player.
    fn broadcast_action_bar(&self, message: &str);

    /// Exact-name player lookup (case-insensitive), like Bukkit's `getPlayerExact`.
    fn get_player_exact(&self, name: &str) -> Option<Player>;

    /// Online players in `world` within `radius` blocks of `(x, y, z)`.
    fn nearby_players(&self, world: &str, center: (f64, f64, f64), radius: f64) -> Vec<Player>;
}

impl ServerBukkitExtra for Server {
    fn broadcast_permission(&self, message: &str, permission: &str) -> usize {
        let mut sent = 0;
        for player in self.get_all_players() {
            if wit_bindgen::block_on(player.has_permission(permission.to_owned())) {
                player.send_system_message(colorize(message), false);
                sent += 1;
            }
        }
        sent
    }

    fn broadcast_title(&self, title: &str, subtitle: &str, fade_in: i32, stay: i32, fade_out: i32) {
        for player in self.get_all_players() {
            player.send_title(title, subtitle, fade_in, stay, fade_out);
        }
    }

    fn broadcast_action_bar(&self, message: &str) {
        for player in self.get_all_players() {
            player.show_actionbar(colorize(message));
        }
    }

    fn get_player_exact(&self, name: &str) -> Option<Player> {
        let needle = name.to_lowercase();
        self.get_all_players()
            .into_iter()
            .find(|p| p.get_name().to_lowercase() == needle)
    }

    fn nearby_players(&self, world: &str, center: (f64, f64, f64), radius: f64) -> Vec<Player> {
        let r2 = radius * radius;
        self.get_all_players()
            .into_iter()
            .filter(|p| {
                if p.get_world().get_name() != world {
                    return false;
                }
                let (x, y, z) = p.get_position();
                (x - center.0).powi(2) + (y - center.1).powi(2) + (z - center.2).powi(2) <= r2
            })
            .collect()
    }
}

/// Bukkit-style [`World`] time helpers (`getTime`/`setTime`, `isDayTime`).
pub trait WorldBukkitExt {
    /// Time of day in ticks, `0..24000`.
    fn time(&self) -> u64;

    /// `true` between sunrise and sunset (ticks `0..13000`).
    fn is_day(&self) -> bool;

    /// Sets the time to morning (tick 1000).
    fn set_day(&self);

    /// Sets the time to night (tick 13000).
    fn set_night(&self);
}

impl WorldBukkitExt for crate::World {
    fn time(&self) -> u64 {
        self.get_time_of_day() % 24_000
    }

    fn is_day(&self) -> bool {
        self.time() < 13_000
    }

    fn set_day(&self) {
        self.set_time_of_day(1_000);
    }

    fn set_night(&self) {
        self.set_time_of_day(13_000);
    }
}

/// Bukkit-style player state helpers (experience, flight, display name).
pub trait PlayerBukkitState {
    /// Gives `levels` experience levels (negative values remove levels).
    fn give_levels(&self, levels: i32);

    /// Gives raw experience points.
    fn give_exp(&self, points: i32);

    /// Allows or forbids flight; forbidding also stops an active flight.
    fn set_flight(&self, allowed: bool);

    /// Sets the display name from a `&`-coloured string.
    fn set_display_name_str(&self, name: &str);

    /// Fills hunger and saturation and zeroes exhaustion.
    fn full_feed(&self);

    /// Absorption ("golden hearts") shortcut.
    fn give_absorption(&self, hearts: f32);

    /// `true` if the player has at most `hearts` hearts of health left.
    fn is_low_health(&self, hearts: f32) -> bool;
}

impl PlayerBukkitState for Player {
    fn give_levels(&self, levels: i32) {
        self.add_experience_levels(levels);
    }

    fn give_exp(&self, points: i32) {
        self.add_experience_points(points);
    }

    fn set_flight(&self, allowed: bool) {
        let mut abilities = self.get_abilities();
        abilities.allow_flying = allowed;
        if !allowed {
            abilities.flying = false;
        }
        self.set_abilities(abilities);
    }

    fn set_display_name_str(&self, name: &str) {
        self.set_display_name(colorize(name));
    }

    fn full_feed(&self) {
        self.set_food_level(20);
        self.set_saturation(20.0);
        self.set_exhaustion(0.0);
    }

    fn give_absorption(&self, hearts: f32) {
        self.set_absorption(hearts * 2.0);
    }

    fn is_low_health(&self, hearts: f32) -> bool {
        self.get_health() <= hearts * 2.0
    }
}

/// Bukkit-style [`Entity`] helpers (`setFireTicks`, `setGlowing`, `setCustomName`, ...).
pub trait EntityBukkitExt {
    /// Sets the entity on fire for `seconds`.
    fn ignite(&self, seconds: i32);

    /// Puts out any fire.
    fn extinguish(&self);

    /// Sets a `&`-coloured custom name and makes it always visible.
    fn set_name(&self, name: &str);

    /// Replaces the velocity with `(x, y, z)` blocks per tick.
    fn launch(&self, x: f64, y: f64, z: f64);

    /// Distance to another entity, or `None` if they are in different worlds.
    fn distance_to(&self, other: &Entity) -> Option<f64>;

    /// Teleports next to `target` (same world).
    fn teleport_to_entity(&self, target: &Entity);
}

impl EntityBukkitExt for Entity {
    fn ignite(&self, seconds: i32) {
        self.set_fire_ticks(seconds.saturating_mul(20));
    }

    fn extinguish(&self) {
        self.set_fire_ticks(0);
    }

    fn set_name(&self, name: &str) {
        self.set_custom_name(colorize(name));
        self.set_custom_name_visible(true);
    }

    fn launch(&self, x: f64, y: f64, z: f64) {
        self.set_velocity((x, y, z));
    }

    fn distance_to(&self, other: &Entity) -> Option<f64> {
        if self.get_world().get_name() != other.get_world().get_name() {
            return None;
        }
        let (ax, ay, az) = self.get_position();
        let (bx, by, bz) = other.get_position();
        Some(((ax - bx).powi(2) + (ay - by).powi(2) + (az - bz).powi(2)).sqrt())
    }

    fn teleport_to_entity(&self, target: &Entity) {
        self.teleport(target.get_position(), target.get_world());
    }
}

/// Bukkit-style [`World`] weather, lightning and messaging helpers.
pub trait WorldBukkitWeather {
    /// Clear weather (no rain, no thunder).
    fn set_clear(&self);

    /// Rain, optionally with thunder.
    fn set_storm(&self, thunder: bool);

    /// `true` while it rains or thunders.
    fn has_storm(&self) -> bool;

    /// Strikes real lightning at a position.
    fn strike(&self, pos: (f64, f64, f64));

    /// Chat message to everyone in this world (`&` codes allowed).
    fn broadcast(&self, message: &str);

    /// Y of the top solid block at `(x, z)` (`getHighestBlockYAt`).
    fn highest_block_y(&self, x: i32, z: i32) -> i32;

    /// Number of loaded entities in this world.
    fn entity_count(&self) -> usize;
}

impl WorldBukkitWeather for crate::World {
    fn set_clear(&self) {
        self.set_raining(false);
        self.set_thundering(false);
    }

    fn set_storm(&self, thunder: bool) {
        self.set_raining(true);
        self.set_thundering(thunder);
    }

    fn has_storm(&self) -> bool {
        self.is_raining() || self.is_thundering()
    }

    fn strike(&self, pos: (f64, f64, f64)) {
        self.strike_lightning(pos, false);
    }

    fn broadcast(&self, message: &str) {
        self.broadcast_system_message(colorize(message), false);
    }

    fn highest_block_y(&self, x: i32, z: i32) -> i32 {
        self.get_top_block_y(x, z)
    }

    fn entity_count(&self) -> usize {
        self.get_entities().len()
    }
}

/// Bukkit-style [`Server`] info helpers.
pub trait ServerBukkitInfo {
    /// Number of online players.
    fn online_count(&self) -> u32;

    /// Names of all loaded worlds.
    fn world_names(&self) -> Vec<String>;

    /// Players currently in the named world (empty if it is not loaded).
    fn players_in(&self, world: &str) -> Vec<Player>;

    /// Ticks per second, capped at 20 like `/tps` shows it.
    fn tps_capped(&self) -> f64;

    /// `true` if a player with this exact name (case-insensitive) is online.
    fn is_online(&self, name: &str) -> bool;
}

impl ServerBukkitInfo for Server {
    fn online_count(&self) -> u32 {
        self.get_player_count()
    }

    fn world_names(&self) -> Vec<String> {
        self.get_all_worlds()
            .iter()
            .map(crate::World::get_name)
            .collect()
    }

    fn players_in(&self, world: &str) -> Vec<Player> {
        match self.get_world_by_name(world) {
            Some(w) => self.get_players_in_world(w),
            None => Vec::new(),
        }
    }

    fn tps_capped(&self) -> f64 {
        self.get_tps().min(20.0)
    }

    fn is_online(&self, name: &str) -> bool {
        let needle = name.to_lowercase();
        self.get_all_players()
            .iter()
            .any(|p| p.get_name().to_lowercase() == needle)
    }
}

/// Inventory-space helpers for [`Player`].
pub trait PlayerBukkitInv {
    /// First empty main-inventory slot, if any.
    fn first_empty_slot(&self) -> Option<u32>;

    /// Number of empty main-inventory slots.
    fn free_slots(&self) -> u32;

    /// `true` if at least one main-inventory slot is empty.
    fn has_free_slot(&self) -> bool;

    /// `true` if no main-inventory slot is empty.
    fn is_inventory_full(&self) -> bool;
}

impl PlayerBukkitInv for Player {
    fn first_empty_slot(&self) -> Option<u32> {
        let inventory = self.get_inventory().as_inventory();
        let size = (inventory.get_size() as usize).min(MAIN_SLOTS) as u32;
        (0..size).find(|slot| inventory.get_item(*slot).is_none())
    }

    fn free_slots(&self) -> u32 {
        let inventory = self.get_inventory().as_inventory();
        let size = (inventory.get_size() as usize).min(MAIN_SLOTS) as u32;
        (0..size)
            .filter(|slot| inventory.get_item(*slot).is_none())
            .count() as u32
    }

    fn has_free_slot(&self) -> bool {
        self.first_empty_slot().is_some()
    }

    fn is_inventory_full(&self) -> bool {
        !self.has_free_slot()
    }
}

/// Fun / admin shortcuts for [`Player`].
pub trait PlayerBukkitFun {
    /// Strikes lightning on the player.
    fn smite(&self);

    /// Throws the player straight up with `power` (blocks per tick).
    fn launch_up(&self, power: f64);

    /// Points the player's compass at their current position.
    fn set_compass_here(&self);

    /// Sets the respawn point to the current position.
    fn set_spawn_here(&self);

    /// Locks the player's movement.
    fn freeze(&self);

    /// Unlocks the player's movement.
    fn unfreeze(&self);

    /// Returns client time and weather to the server's.
    fn reset_client_view(&self);

    /// Locks the client's time of day to `ticks` (absolute, not moving).
    fn lock_time(&self, ticks: u64);

    /// Colour code for the ping: `&a` under 80 ms, `&e` under 200 ms, else `&c`.
    fn ping_color(&self) -> &'static str;
}

impl PlayerBukkitFun for Player {
    fn smite(&self) {
        self.get_world()
            .strike_lightning(self.get_position(), false);
    }

    fn launch_up(&self, power: f64) {
        self.set_velocity((0.0, power, 0.0));
    }

    fn set_compass_here(&self) {
        self.set_compass_target(self.get_position());
    }

    fn set_spawn_here(&self) {
        self.set_respawn_location(self.get_position());
    }

    fn freeze(&self) {
        self.set_movement_locked(true);
    }

    fn unfreeze(&self) {
        self.set_movement_locked(false);
    }

    fn reset_client_view(&self) {
        self.reset_player_time();
        self.reset_player_weather();
    }

    fn lock_time(&self, ticks: u64) {
        self.set_player_time(ticks, false);
    }

    fn ping_color(&self) -> &'static str {
        match self.get_ping() {
            0..=79 => "&a",
            80..=199 => "&e",
            _ => "&c",
        }
    }
}

/// Vanish helpers (`hidePlayer` / `showPlayer` against everyone).
pub trait PlayerBukkitVanish {
    /// Hides this player from every other online player.
    fn vanish(&self, server: &Server);

    /// Shows this player to every other online player again.
    fn unvanish(&self, server: &Server);
}

impl PlayerBukkitVanish for Player {
    fn vanish(&self, server: &Server) {
        let me = self.get_id();
        for other in server.get_all_players() {
            let id = other.get_id();
            if (id.high, id.low) != (me.high, me.low) {
                if let Some(me_player) = server.get_player_by_uuid(crate::uuid::Uuid {
                    high: me.high,
                    low: me.low,
                }) {
                    other.hide_player(me_player);
                }
            }
        }
    }

    fn unvanish(&self, server: &Server) {
        let me = self.get_id();
        for other in server.get_all_players() {
            let id = other.get_id();
            if (id.high, id.low) != (me.high, me.low) {
                if let Some(me_player) = server.get_player_by_uuid(crate::uuid::Uuid {
                    high: me.high,
                    low: me.low,
                }) {
                    other.show_player(me_player);
                }
            }
        }
    }
}

/// Staff and ping helpers for [`Server`].
pub trait ServerBukkitStaff {
    /// Online players holding `permission`.
    fn players_with_permission(&self, permission: &str) -> Vec<Player>;

    /// Message everyone except `skip` (`&` codes allowed).
    fn broadcast_except(&self, skip: &Player, message: &str);

    /// Average ping of online players in ms (0 if nobody is online).
    fn average_ping(&self) -> u32;

    /// Online player with the highest ping.
    fn highest_ping_player(&self) -> Option<Player>;
}

impl ServerBukkitStaff for Server {
    fn players_with_permission(&self, permission: &str) -> Vec<Player> {
        self.get_all_players()
            .into_iter()
            .filter(|p| wit_bindgen::block_on(p.has_permission(permission.to_owned())))
            .collect()
    }

    fn broadcast_except(&self, skip: &Player, message: &str) {
        let me = skip.get_id();
        for player in self.get_all_players() {
            let id = player.get_id();
            if (id.high, id.low) != (me.high, me.low) {
                player.send_system_message(colorize(message), false);
            }
        }
    }

    fn average_ping(&self) -> u32 {
        let players = self.get_all_players();
        if players.is_empty() {
            return 0;
        }
        let total: u64 = players.iter().map(|p| u64::from(p.get_ping())).sum();
        (total / players.len() as u64) as u32
    }

    fn highest_ping_player(&self) -> Option<Player> {
        self.get_all_players()
            .into_iter()
            .max_by_key(Player::get_ping)
    }
}

/// Entity-search helpers for [`World`](crate::World).
pub trait WorldBukkitEntities {
    /// Entities within `radius` blocks of `center`.
    fn entities_near(&self, center: (f64, f64, f64), radius: f64) -> Vec<Entity>;

    /// Closest entity to `center` within `radius`.
    fn nearest_entity(&self, center: (f64, f64, f64), radius: f64) -> Option<Entity>;
}

fn dist2(a: (f64, f64, f64), b: (f64, f64, f64)) -> f64 {
    (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)
}

impl WorldBukkitEntities for crate::World {
    fn entities_near(&self, center: (f64, f64, f64), radius: f64) -> Vec<Entity> {
        let r2 = radius * radius;
        self.get_entities()
            .into_iter()
            .filter(|e| dist2(e.get_position(), center) <= r2)
            .collect()
    }

    fn nearest_entity(&self, center: (f64, f64, f64), radius: f64) -> Option<Entity> {
        let r2 = radius * radius;
        self.get_entities()
            .into_iter()
            .map(|e| (dist2(e.get_position(), center), e))
            .filter(|(d, _)| *d <= r2)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, e)| e)
    }
}

/// In-game clock helpers for [`World`](crate::World).
pub trait WorldBukkitClock {
    /// Whole in-game days since the world was created.
    fn day_count(&self) -> u64;

    /// `true` from dusk to dawn (ticks `13000..24000`).
    fn is_night(&self) -> bool;

    /// Time of day as `HH:MM` (tick 0 = 06:00, like the vanilla clock).
    fn clock_string(&self) -> String;
}

impl WorldBukkitClock for crate::World {
    fn day_count(&self) -> u64 {
        self.get_time_of_day() / 24_000
    }

    fn is_night(&self) -> bool {
        self.get_time_of_day() % 24_000 >= 13_000
    }

    fn clock_string(&self) -> String {
        let t = self.get_time_of_day() % 24_000;
        let hour = (t / 1_000 + 6) % 24;
        let minute = (t % 1_000) * 60 / 1_000;
        format!("{hour:02}:{minute:02}")
    }
}

/// Flag toggles for [`Entity`] (`setGlowing`, `setInvisible`, `setGravity`, ...).
pub trait EntityBukkitFlags {
    /// Turns the glow outline on or off.
    fn set_glow(&self, on: bool);

    /// Makes the entity invisible or visible.
    fn set_invis(&self, on: bool);

    /// Turns gravity off (floating) or on.
    fn set_floating(&self, floating: bool);

    /// Mutes or unmutes the entity's sounds.
    fn set_muted(&self, muted: bool);

    /// `true` while burning.
    fn is_burning(&self) -> bool;
}

impl EntityBukkitFlags for Entity {
    fn set_glow(&self, on: bool) {
        self.set_glowing(on);
    }

    fn set_invis(&self, on: bool) {
        self.set_invisible(on);
    }

    fn set_floating(&self, floating: bool) {
        self.set_has_gravity(!floating);
    }

    fn set_muted(&self, muted: bool) {
        self.set_silent(muted);
    }

    fn is_burning(&self) -> bool {
        self.is_on_fire()
    }
}

/// Health helpers for [`LivingEntity`].
pub trait LivingBukkitExt {
    /// Restores health to the maximum.
    fn heal_full(&self);

    /// `true` while not dead.
    fn is_alive(&self) -> bool;

    /// Health as a fraction of max health, `0.0..=1.0`.
    fn hp_fraction(&self) -> f32;

    /// Sets max health and fills it.
    fn set_max_hp_full(&self, max: f32);
}

impl LivingBukkitExt for crate::LivingEntity {
    fn heal_full(&self) {
        self.set_health(self.get_max_health());
    }

    fn is_alive(&self) -> bool {
        !self.is_dead()
    }

    fn hp_fraction(&self) -> f32 {
        let max = self.get_max_health();
        if max <= 0.0 {
            0.0
        } else {
            (self.get_health() / max).clamp(0.0, 1.0)
        }
    }

    fn set_max_hp_full(&self, max: f32) {
        self.set_max_health(max);
        self.set_health(max);
    }
}

/// Cooldown shortcuts for [`Player`] (group cooldowns and item cooldowns).
pub trait PlayerBukkitCooldown {
    /// Starts a named cooldown for `seconds`.
    fn start_cooldown_secs(&self, group: &str, seconds: i32);

    /// `true` while the named cooldown runs.
    fn on_cooldown(&self, group: &str) -> bool;

    /// Starts the client-side cooldown overlay for an item id (e.g. `minecraft:ender_pearl`).
    fn item_cooldown_secs(&self, item_id: &str, seconds: i32);

    /// `true` while the item has a cooldown.
    fn item_on_cooldown(&self, item_id: &str) -> bool;
}

impl PlayerBukkitCooldown for Player {
    fn start_cooldown_secs(&self, group: &str, seconds: i32) {
        self.start_cooldown(group, seconds.saturating_mul(20));
    }

    fn on_cooldown(&self, group: &str) -> bool {
        self.is_on_cooldown(group)
    }

    fn item_cooldown_secs(&self, item_id: &str, seconds: i32) {
        self.set_item_cooldown(item_id, seconds.saturating_mul(20));
    }

    fn item_on_cooldown(&self, item_id: &str) -> bool {
        self.has_item_cooldown(item_id)
    }
}

/// Advancement shortcuts for [`Player`].
pub trait PlayerBukkitAdvance {
    /// Grants an advancement; `false` if unknown or already done.
    fn grant_advancement(&self, id: &str) -> bool;

    /// Takes an advancement away.
    fn take_advancement(&self, id: &str) -> bool;

    /// `true` if the advancement is complete.
    fn did_advancement(&self, id: &str) -> bool;

    /// Number of completed advancements.
    fn advancement_count(&self) -> usize;
}

impl PlayerBukkitAdvance for Player {
    fn grant_advancement(&self, id: &str) -> bool {
        wit_bindgen::block_on(self.award_advancement(id.to_owned()))
    }

    fn take_advancement(&self, id: &str) -> bool {
        self.revoke_advancement(id)
    }

    fn did_advancement(&self, id: &str) -> bool {
        self.has_advancement(id)
    }

    fn advancement_count(&self) -> usize {
        self.get_completed_advancements().len()
    }
}

/// Gear and god-mode helpers for [`Player`].
pub trait PlayerBukkitGear {
    /// Item in the selected hotbar slot.
    fn held_item(&self) -> Option<ItemStack>;

    /// How many of helmet, chestplate, leggings and boots are worn (0-4).
    fn armor_pieces(&self) -> u32;

    /// `true` if no armor is worn.
    fn is_unarmored(&self) -> bool;

    /// Turns invulnerability on or off.
    fn god_mode(&self, on: bool);

    /// `true` if the ender chest has no items.
    fn ender_chest_empty(&self) -> bool;
}

impl PlayerBukkitGear for Player {
    fn held_item(&self) -> Option<ItemStack> {
        let inventory = self.get_inventory();
        let slot = u32::from(inventory.get_selected_slot());
        inventory.as_inventory().get_item(slot)
    }

    fn armor_pieces(&self) -> u32 {
        let inv = self.get_inventory();
        u32::from(inv.get_helmet().is_some())
            + u32::from(inv.get_chestplate().is_some())
            + u32::from(inv.get_leggings().is_some())
            + u32::from(inv.get_boots().is_some())
    }

    fn is_unarmored(&self) -> bool {
        self.armor_pieces() == 0
    }

    fn god_mode(&self, on: bool) {
        self.set_invulnerable(on);
    }

    fn ender_chest_empty(&self) -> bool {
        self.get_ender_chest().is_empty()
    }
}

/// Centered text and divider helpers for [`Player`] chat.
pub trait PlayerBukkitChat {
    /// Sends a line padded with spaces so it sits near the middle of chat.
    fn send_centered(&self, message: &str);

    /// Sends a divider line of `len` copies of `ch` (`&` codes allowed in `color`).
    fn send_divider(&self, color: &str, ch: char, len: usize);
}

impl PlayerBukkitChat for Player {
    fn send_centered(&self, message: &str) {
        const CHAT_WIDTH: usize = 53;
        let visible = crate::messages::strip_color_codes(message).chars().count();
        let pad = CHAT_WIDTH.saturating_sub(visible) / 2;
        let line = format!("{}{}", " ".repeat(pad), message);
        self.send_system_message(colorize(&line), false);
    }

    fn send_divider(&self, color: &str, ch: char, len: usize) {
        let line = format!("{color}{}", ch.to_string().repeat(len));
        self.send_system_message(colorize(&line), false);
    }
}

/// Server health and per-world broadcast helpers.
pub trait ServerBukkitHealth {
    /// `"&aGood"`, `"&eLaggy"` or `"&cBad"` from the current TPS.
    fn lag_status(&self) -> &'static str;

    /// Milliseconds per tick.
    fn mspt(&self) -> f64;

    /// Game version string.
    fn game_version(&self) -> String;

    /// Chat message to everyone in one world; returns `false` if the world is not loaded.
    fn broadcast_world(&self, world: &str, message: &str) -> bool;

    /// Saves all worlds.
    fn save_everything(&self) -> Result<(), String>;
}

impl ServerBukkitHealth for Server {
    fn lag_status(&self) -> &'static str {
        let tps = self.get_tps();
        if tps >= 19.0 {
            "&aGood"
        } else if tps >= 15.0 {
            "&eLaggy"
        } else {
            "&cBad"
        }
    }

    fn mspt(&self) -> f64 {
        self.get_mspt()
    }

    fn game_version(&self) -> String {
        self.get_minecraft_version()
    }

    fn broadcast_world(&self, world: &str, message: &str) -> bool {
        match self.get_world_by_name(world) {
            Some(w) => {
                w.broadcast_system_message(colorize(message), false);
                true
            }
            None => false,
        }
    }

    fn save_everything(&self) -> Result<(), String> {
        wit_bindgen::block_on(self.save_all())
    }
}

/// Facing and fall helpers for [`Entity`].
pub trait EntityBukkitLook {
    /// Turns the entity to face a point.
    fn look_at(&self, target: (f64, f64, f64));

    /// Turns the entity to face another entity.
    fn face(&self, other: &Entity);

    /// Resets fall distance (cancels fall damage).
    fn reset_fall(&self);

    /// `true` while not on the ground.
    fn is_airborne(&self) -> bool;

    /// Hides the custom name tag.
    fn hide_name(&self);
}

impl EntityBukkitLook for Entity {
    fn look_at(&self, target: (f64, f64, f64)) {
        let (x, y, z) = self.get_position();
        let (dx, dy, dz) = (target.0 - x, target.1 - y, target.2 - z);
        let yaw = (-dx).atan2(dz).to_degrees() as f32;
        let pitch = (-dy).atan2(dx.hypot(dz)).to_degrees() as f32;
        self.set_rotation(yaw, pitch);
    }

    fn face(&self, other: &Entity) {
        self.look_at(other.get_position());
    }

    fn reset_fall(&self) {
        self.set_fall_distance(0.0);
    }

    fn is_airborne(&self) -> bool {
        !self.is_on_ground()
    }

    fn hide_name(&self) {
        self.set_custom_name_visible(false);
    }
}

/// Gear and absorption helpers for [`LivingEntity`](crate::LivingEntity).
pub trait LivingBukkitGear {
    /// Removes all worn equipment.
    fn strip_gear(&self);

    /// Sets absorption in hearts.
    fn set_hearts_absorption(&self, hearts: f32);
}

impl LivingBukkitGear for crate::LivingEntity {
    fn strip_gear(&self) {
        self.clear_equipment();
    }

    fn set_hearts_absorption(&self, hearts: f32) {
        self.set_absorption(hearts * 2.0);
    }
}

/// Height helpers for [`World`](crate::World).
pub trait WorldBukkitHeight {
    /// Y of the first free block above the top solid block at `(x, z)`.
    fn ground_y(&self, x: i32, z: i32) -> i32;

    /// `true` if `y` is under sea level.
    fn is_below_sea_level(&self, y: i32) -> bool;

    /// Lowest build height.
    fn bottom_y(&self) -> i32;
}

impl WorldBukkitHeight for crate::World {
    fn ground_y(&self, x: i32, z: i32) -> i32 {
        self.get_top_block_y(x, z) + 1
    }

    fn is_below_sea_level(&self, y: i32) -> bool {
        y < self.get_sea_level()
    }

    fn bottom_y(&self) -> i32 {
        self.get_min_y()
    }
}
