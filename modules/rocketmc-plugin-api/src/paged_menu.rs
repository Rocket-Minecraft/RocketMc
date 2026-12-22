//! Multi-page chest menus with previous/next buttons, built on [`Menu`].
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::{paged_menu::{PagedMenu, PagedItem}, item_builder::ItemBuilder, Item};
//! use std::sync::Arc;
//!
//! let items = (1..=100)
//!     .map(|n| PagedItem::new(move || ItemBuilder::new(Item::Stone).name(&format!("&7#{n}")).build())
//!         .on_click(move |_server, click| click.player.send_message(&format!("clicked {n}"))))
//!     .collect();
//! PagedMenu::new("&8Items", items).open(&player, 0);
//! ```
//!
//! Needs [`menu::install`](crate::menu::install) like any other menu. Items are
//! created lazily by factory closures because `ItemStack` handles cannot be cloned.
//! Layout: 45 content slots plus a bottom navigation row (previous at slot 45,
//! page indicator at 49, next at 53).

use crate::{
    Item, ItemStack, Player, Server,
    item_builder::ItemBuilder,
    menu::{Menu, MenuClick},
};
use std::sync::Arc;

/// Content slots per page.
pub const PER_PAGE: usize = 45;
const PREV_SLOT: u32 = 45;
const INFO_SLOT: u32 = 49;
const NEXT_SLOT: u32 = 53;

type Factory = Arc<dyn Fn() -> ItemStack + Send + Sync>;
type Handler = Arc<dyn Fn(Server, MenuClick) + Send + Sync>;

/// One entry of a [`PagedMenu`].
pub struct PagedItem {
    make: Factory,
    on_click: Option<Handler>,
}

impl PagedItem {
    /// Creates an entry from an item factory.
    pub fn new<F>(make: F) -> Self
    where
        F: Fn() -> ItemStack + Send + Sync + 'static,
    {
        Self {
            make: Arc::new(make),
            on_click: None,
        }
    }

    /// Runs `handler` when this entry is clicked.
    #[must_use]
    pub fn on_click<F>(mut self, handler: F) -> Self
    where
        F: Fn(Server, MenuClick) + Send + Sync + 'static,
    {
        self.on_click = Some(Arc::new(handler));
        self
    }
}

struct Inner {
    title: String,
    items: Vec<PagedItem>,
}

/// A list of entries shown across several chest pages.
#[derive(Clone)]
pub struct PagedMenu {
    inner: Arc<Inner>,
}

/// Number of pages needed for `len` entries (always at least 1).
#[must_use]
pub const fn page_count(len: usize) -> usize {
    if len == 0 { 1 } else { len.div_ceil(PER_PAGE) }
}

impl PagedMenu {
    /// Creates a paged menu. `title` supports `&` colour codes; the page
    /// number is appended automatically.
    #[must_use]
    pub fn new(title: &str, items: Vec<PagedItem>) -> Self {
        Self {
            inner: Arc::new(Inner {
                title: title.to_string(),
                items,
            }),
        }
    }

    /// Number of pages.
    #[must_use]
    pub fn pages(&self) -> usize {
        page_count(self.inner.items.len())
    }

    /// Opens `page` (0-based, clamped) for the player.
    pub fn open(&self, player: &Player, page: usize) {
        let pages = self.pages();
        let page = page.min(pages - 1);
        let mut menu = Menu::new(
            6,
            &format!("{} &8({}/{})", self.inner.title, page + 1, pages),
        );

        let start = page * PER_PAGE;
        let end = (start + PER_PAGE).min(self.inner.items.len());
        for (slot, entry) in self.inner.items[start..end].iter().enumerate() {
            let slot = slot as u32;
            match &entry.on_click {
                Some(handler) => {
                    let handler = Arc::clone(handler);
                    menu.set_button(slot, (entry.make)(), move |s, c| handler(s, c));
                }
                None => {
                    menu.set_item(slot, (entry.make)());
                }
            }
        }

        menu.set_item(
            INFO_SLOT,
            ItemBuilder::new(Item::Paper)
                .name(&format!("&ePage {}/{}", page + 1, pages))
                .build(),
        );
        if page > 0 {
            let this = self.clone();
            menu.set_button(
                PREV_SLOT,
                ItemBuilder::new(Item::Arrow)
                    .name("&aPrevious page")
                    .build(),
                move |_server, click| this.open(&click.player, page - 1),
            );
        }
        if page + 1 < pages {
            let this = self.clone();
            menu.set_button(
                NEXT_SLOT,
                ItemBuilder::new(Item::Arrow).name("&aNext page").build(),
                move |_server, click| this.open(&click.player, page + 1),
            );
        }
        menu.fill_empty(|| {
            ItemBuilder::new(Item::BlackStainedGlassPane)
                .name(" ")
                .build()
        });
        menu.open(player);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_math() {
        assert_eq!(page_count(0), 1);
        assert_eq!(page_count(1), 1);
        assert_eq!(page_count(45), 1);
        assert_eq!(page_count(46), 2);
        assert_eq!(page_count(90), 2);
        assert_eq!(page_count(91), 3);
    }
}
