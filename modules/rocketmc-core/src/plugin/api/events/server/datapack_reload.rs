use rocketmc_macros::Event;

/// An event that fires after the server's datapacks have been reloaded.
///
/// Fired at the end of `Server::reload_datapacks`: after the packs are loaded, the
/// `#minecraft:load` functions have run and the recipe book was re-sent to players.
/// That covers `/reload` and `/datapack enable` / `disable`. It is not cancellable.
#[derive(Event, Clone)]
pub struct DatapackReloadEvent {
    /// The ids of the datapacks enabled after the reload, in load order.
    pub enabled_packs: Vec<String>,
}

impl DatapackReloadEvent {
    /// Creates a new `DatapackReloadEvent`.
    #[must_use]
    pub const fn new(enabled_packs: Vec<String>) -> Self {
        Self { enabled_packs }
    }
}
