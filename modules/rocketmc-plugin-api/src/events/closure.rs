//! Closure-based event registration (Bukkit-style listeners without a handler type).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::{Context, events::{PlayerJoinEvent, EventPriority}};
//!
//! fn on_load(&self, ctx: Context) -> Result<()> {
//!     // Observe an event (never modifies it).
//!     ctx.listen::<PlayerJoinEvent, _>(|_server, event| {
//!         tracing::info!("{} joined", event.player.get_name());
//!     })?;
//!
//!     // Modify / cancel an event.
//!     ctx.on::<PlayerJoinEvent, _>(EventPriority::Normal, |_server, mut event| {
//!         event.cancelled = false;
//!         event
//!     })?;
//!     Ok(())
//! }
//! ```

use super::{EventHandler, FromIntoEvent};
use crate::{Context, Result, Server, wit::rocketmc::plugin::event::EventPriority};

struct ModifyHandler<F>(F);

impl<E, F> EventHandler<E> for ModifyHandler<F>
where
    E: FromIntoEvent,
    F: Fn(Server, E::Data) -> E::Data,
{
    fn handle(&self, server: Server, event: E::Data) -> E::Data {
        (self.0)(server, event)
    }
}

struct ObserveHandler<F>(F);

impl<E, F> EventHandler<E> for ObserveHandler<F>
where
    E: FromIntoEvent,
    F: Fn(Server, &E::Data),
{
    fn handle(&self, server: Server, event: E::Data) -> E::Data {
        (self.0)(server, &event);
        event
    }
}

impl Context {
    /// Registers a closure that receives the event data and returns the
    /// (possibly modified) data. The event is registered as *blocking*, so
    /// changes such as `cancelled = true` take effect.
    ///
    /// # Errors
    /// Returns an error if the handler table cannot be locked.
    pub fn on<E, F>(&self, priority: EventPriority, handler: F) -> Result<u32>
    where
        E: FromIntoEvent + Send + Sync + 'static,
        F: Fn(Server, E::Data) -> E::Data + Send + Sync + 'static,
    {
        self.register_event_handler::<E, _>(ModifyHandler(handler), priority, true)
    }

    /// Registers a read-only closure for an event. The event is registered as
    /// non-blocking, so the host does not wait for the handler's result.
    ///
    /// # Errors
    /// Returns an error if the handler table cannot be locked.
    pub fn listen<E, F>(&self, handler: F) -> Result<u32>
    where
        E: FromIntoEvent + Send + Sync + 'static,
        F: Fn(Server, &E::Data) + Send + Sync + 'static,
    {
        self.register_event_handler::<E, _>(ObserveHandler(handler), EventPriority::Normal, false)
    }
}
