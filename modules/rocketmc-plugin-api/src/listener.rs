//! Bukkit-style `Listener` objects: one type that owns many event handlers.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::{listener::Listener, events::*, prelude::*};
//! use std::sync::Arc;
//!
//! struct Greeter { greeting: String }
//!
//! impl Greeter {
//!     fn on_join(&self, _server: Server, e: &PlayerJoinEventData) {
//!         e.player.send_message(&self.greeting);
//!     }
//! }
//!
//! impl Listener for Greeter {
//!     fn register(self: Arc<Self>, ctx: &Context) -> Result<()> {
//!         ctx.listen_with::<PlayerJoinEvent, _>(&self, Self::on_join)?;
//!         Ok(())
//!     }
//! }
//!
//! // in on_load:
//! ctx.register_listener(Arc::new(Greeter { greeting: "&aHi!".into() }))?;
//! ```

use crate::{
    Context, Result, Server,
    events::{EventPriority, FromIntoEvent},
};
use std::sync::Arc;

/// An object that registers its own event handlers.
pub trait Listener: Send + Sync + 'static {
    /// Registers all handlers of this listener. Use
    /// [`Context::on_with`] / [`Context::listen_with`] with `&self`.
    ///
    /// # Errors
    /// Return an error if a handler could not be registered.
    fn register(self: Arc<Self>, context: &Context) -> Result<()>;
}

impl Context {
    /// Registers a [`Listener`] (Bukkit's `registerEvents`).
    ///
    /// # Errors
    /// Propagates errors from [`Listener::register`].
    pub fn register_listener<L: Listener>(&self, listener: Arc<L>) -> Result<()> {
        listener.register(self)
    }

    /// Registers a modifying handler that is a method of `listener`.
    ///
    /// # Errors
    /// Returns an error if the handler could not be registered.
    pub fn on_with<E, L, F>(
        &self,
        listener: &Arc<L>,
        priority: EventPriority,
        handler: F,
    ) -> Result<u32>
    where
        E: FromIntoEvent + Send + Sync + 'static,
        L: Send + Sync + 'static,
        F: Fn(&L, Server, E::Data) -> E::Data + Send + Sync + 'static,
    {
        let listener = Arc::clone(listener);
        self.on::<E, _>(priority, move |server, data| {
            handler(&listener, server, data)
        })
    }

    /// Registers a read-only handler that is a method of `listener`.
    ///
    /// # Errors
    /// Returns an error if the handler could not be registered.
    pub fn listen_with<E, L, F>(&self, listener: &Arc<L>, handler: F) -> Result<u32>
    where
        E: FromIntoEvent + Send + Sync + 'static,
        L: Send + Sync + 'static,
        F: Fn(&L, Server, &E::Data) + Send + Sync + 'static,
    {
        let listener = Arc::clone(listener);
        self.listen::<E, _>(move |server, data| handler(&listener, server, data))
    }
}
