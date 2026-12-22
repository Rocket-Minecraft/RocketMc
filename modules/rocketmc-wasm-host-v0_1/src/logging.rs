use crate::rocketmc;
use rocketmc_wasm_host_common::{logging::log_tracing, state::PluginHostState};

impl rocketmc::plugin::logging::Host for PluginHostState {
    fn log(
        &mut self,
        level: rocketmc::plugin::logging::Level,
        message: String,
    ) -> wasmtime::Result<()> {
        match level {
            rocketmc::plugin::logging::Level::Trace => tracing::trace!("[plugin] {message}"),
            rocketmc::plugin::logging::Level::Debug => tracing::debug!("[plugin] {message}"),
            rocketmc::plugin::logging::Level::Info => tracing::info!("[plugin] {message}"),
            rocketmc::plugin::logging::Level::Warn => tracing::warn!("[plugin] {message}"),
            rocketmc::plugin::logging::Level::Error => tracing::error!("[plugin] {message}"),
        }
        Ok(())
    }

    fn log_tracing(&mut self, event: Vec<u8>) -> wasmtime::Result<()> {
        log_tracing(&event);
        Ok(())
    }
}
