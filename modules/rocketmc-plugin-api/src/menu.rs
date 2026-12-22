//! Click-driven inventory menus (the classic Bukkit "GUI menu" pattern).
//!
//! A [`Menu`] wraps a [`Gui`] and lets you attach a handler to every slot.
//! Call [`install`] once in `on_load` so clicks, drags and closes are routed.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::{menu::{self, Menu}, item_builder::ItemBuilder, Item};
//!
//! fn on_load(&self, ctx: Context) -> Result<()> {
//!     menu::install(&ctx)?;
//!     Ok(())
//! }
//!
//! fn open_shop(player: &Player) {
//!     let mut menu = Menu::new(3, "&8Shop");
//!     menu.set_button(13, ItemBuilder::new(Item::Diamond).name("&bBuy").build(), |_server, click| {
//!         click.player.send_message("&aBought!");
//!     });
//!     menu.fill_empty(|| ItemBuilder::new(Item::GrayStainedGlassPane).name(" ").build());
//!     menu.open(player);   // consumes the menu: build a fresh one per open
//! }
//! ```
//!
//! Clicks inside an open menu are always cancelled, so items cannot be taken
//! out or moved into it.

use crate::{
    Context, ItemStack, Player, Result, Server,
    events::{EventPriority, InventoryClickEvent, InventoryCloseEvent, InventoryDragEvent},
    gui::Gui,
    messages::colorize,
    wit::rocketmc::plugin::{common::ClickType, screens::Screen},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex},
};

/// Information passed to a button's click handler.
pub struct MenuClick {
    /// The player who clicked.
    pub player: Player,
    /// The clicked slot inside the menu.
    pub slot: u32,
    /// How the slot was clicked.
    pub click_type: ClickType,
}

type ClickHandler = Arc<dyn Fn(Server, MenuClick) + Send + Sync>;
type CloseHandler = Arc<dyn Fn(Server, Player) + Send + Sync>;

struct OpenMenu {
    size: u32,
    handlers: BTreeMap<u32, ClickHandler>,
    on_close: Option<CloseHandler>,
}

type PlayerKey = (u64, u64);

static OPEN_MENUS: Mutex<Option<HashMap<PlayerKey, Arc<OpenMenu>>>> = Mutex::new(None);

fn key_of(player: &Player) -> PlayerKey {
    let id = player.get_id();
    (id.high, id.low)
}

fn with_menus<R>(f: impl FnOnce(&mut HashMap<PlayerKey, Arc<OpenMenu>>) -> R) -> R {
    let mut guard = OPEN_MENUS.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(HashMap::new))
}

fn screen_for_rows(rows: u8) -> Screen {
    match rows.clamp(1, 6) {
        1 => Screen::Generic9x1,
        2 => Screen::Generic9x2,
        3 => Screen::Generic9x3,
        4 => Screen::Generic9x4,
        5 => Screen::Generic9x5,
        _ => Screen::Generic9x6,
    }
}

/// A chest-style menu with per-slot click handlers.
pub struct Menu {
    gui: Gui,
    size: u32,
    used: BTreeSet<u32>,
    handlers: BTreeMap<u32, ClickHandler>,
    on_close: Option<CloseHandler>,
}

impl Menu {
    /// Creates a menu with `rows` rows (1–6) and a title (`&` colour codes allowed).
    #[must_use]
    pub fn new(rows: u8, title: &str) -> Self {
        let rows = rows.clamp(1, 6);
        Self {
            gui: Gui::new(screen_for_rows(rows), colorize(title)),
            size: u32::from(rows) * 9,
            used: BTreeSet::new(),
            handlers: BTreeMap::new(),
            on_close: None,
        }
    }

    /// Number of slots in the menu.
    #[must_use]
    pub const fn size(&self) -> u32 {
        self.size
    }

    /// Places a decorative (non-clickable) item. Out-of-range slots are ignored.
    pub fn set_item(&mut self, slot: u32, item: ItemStack) -> &mut Self {
        if slot < self.size {
            self.gui.set_item(slot, item);
            self.used.insert(slot);
        }
        self
    }

    /// Places an item and runs `handler` whenever it is clicked.
    pub fn set_button<F>(&mut self, slot: u32, item: ItemStack, handler: F) -> &mut Self
    where
        F: Fn(Server, MenuClick) + Send + Sync + 'static,
    {
        if slot < self.size {
            self.set_item(slot, item);
            self.handlers.insert(slot, Arc::new(handler));
        }
        self
    }

    /// Fills every slot that has no item yet using the given item factory
    /// (typically a named glass pane).
    pub fn fill_empty<F: FnMut() -> ItemStack>(&mut self, mut make: F) -> &mut Self {
        for slot in 0..self.size {
            if !self.used.contains(&slot) {
                self.set_item(slot, make());
            }
        }
        self
    }

    /// Runs `handler` when a player closes this menu.
    pub fn on_close<F>(&mut self, handler: F) -> &mut Self
    where
        F: Fn(Server, Player) + Send + Sync + 'static,
    {
        self.on_close = Some(Arc::new(handler));
        self
    }

    /// Opens the menu for a player and consumes it (build a fresh menu per
    /// open). Requires [`install`] to have been called.
    pub fn open(self, player: &Player) {
        let state = Arc::new(OpenMenu {
            size: self.size,
            handlers: self.handlers,
            on_close: self.on_close,
        });
        // Opening a new window closes the previous one first, which fires a
        // close event; register afterwards so that event cannot remove us.
        player.open_gui(self.gui);
        with_menus(|menus| {
            menus.insert(key_of(player), state);
        });
    }
}

/// Returns `true` if the player currently has a [`Menu`] open.
#[must_use]
pub fn has_open_menu(player: &Player) -> bool {
    with_menus(|menus| menus.contains_key(&key_of(player)))
}

/// Registers the event handlers that make [`Menu`]s work. Call once in `on_load`.
///
/// # Errors
/// Returns an error if an event handler could not be registered.
pub fn install(context: &Context) -> Result<()> {
    context.on::<InventoryClickEvent, _>(EventPriority::Normal, |server, mut event| {
        let state = with_menus(|menus| menus.get(&key_of(&event.player)).cloned());
        let Some(state) = state else {
            return event;
        };
        let raw = i32::from(event.raw_slot);
        let in_menu = raw >= 0 && (raw as u32) < state.size;
        let moves_items_in = matches!(
            event.click_type,
            ClickType::ShiftLeft | ClickType::ShiftRight | ClickType::DoubleClick
        );
        if in_menu || moves_items_in {
            event.cancelled = true;
        }
        if in_menu {
            if let Some(handler) = state.handlers.get(&(raw as u32)).cloned() {
                if let Some(player) = server.get_player_by_uuid(event.player.get_id()) {
                    handler(
                        server,
                        MenuClick {
                            player,
                            slot: raw as u32,
                            click_type: event.click_type,
                        },
                    );
                }
            }
        }
        event
    })?;

    context.on::<InventoryDragEvent, _>(EventPriority::Normal, |_server, mut event| {
        if has_open_menu(&event.player) {
            event.cancelled = true;
        }
        event
    })?;

    context.on::<InventoryCloseEvent, _>(EventPriority::Normal, |server, event| {
        let state = with_menus(|menus| menus.remove(&key_of(&event.player)));
        if let Some(handler) = state.and_then(|s| s.on_close.clone()) {
            if let Some(player) = server.get_player_by_uuid(event.player.get_id()) {
                handler(server, player);
            }
        }
        event
    })?;

    Ok(())
}
