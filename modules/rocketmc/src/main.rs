#![deny(clippy::unwrap_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]
// Don't warn on event sending macros
#![recursion_limit = "512"]

#[cfg(target_os = "wasi")]
compile_error!("Compiling for WASI targets is not supported!");

mod args;
mod banner;
mod crash;
mod signals;

use rocketmc_config::{LoadConfiguration, RocketMcConfig};
use rocketmc_core::plugin::loader::PluginLoader;
use rocketmc_core::{RocketMcServer, SERVER_EXIT_CODE, data::VanillaData};
use rocketmc_util::text::{TextComponent, color::NamedColor};
use rocketmc_wasm_host::WasmPluginLoader;
use std::{process::exit, sync::Arc, sync::atomic::Ordering, time::Instant};
use tracing::info;

// WARNING: All rayon calls from the tokio runtime must be non-blocking! This includes things
// like `par_iter`. These should be spawned in the the rayon pool and then passed to the tokio
// runtime with a channel! See `Level::fetch_chunks` as an example!
#[allow(clippy::too_many_lines)]
#[tokio::main]
async fn main() {
    crash::register_main_thread();

    // reqwest is built with `rustls-no-provider`, so pick the ring provider (the one
    // wasmtime-wasi-http/rtc already force) before any client can be constructed.
    let _ = rustls::crypto::ring::default_provider().install_default();

    // Initialize global Rayon thread pool with named worker threads
    let _ = rayon::ThreadPoolBuilder::new()
        .thread_name(|i| format!("Rayon-Worker-{i}"))
        .build_global();

    crash::install_panic_hook();

    #[cfg(feature = "console-subscriber")]
    console_subscriber::init();
    let time = Instant::now();

    let exec_dir = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));

    let config = RocketMcConfig::load(&exec_dir);

    if args::has_init_settings_arg(std::env::args().skip(1)) {
        exit(0);
    }

    let vanilla_data = VanillaData::load();

    rocketmc_core::init_logger(&config.advanced);

    if let Some(target_arg) = args::parse_convert_world_arg(std::env::args().skip(1)) {
        let anvil_default = match &config.advanced.world.chunk {
            rocketmc_config::chunk::ChunkConfig::Anvil(cfg) => cfg.clone(),
            _ => rocketmc_config::chunk::AnvilChunkConfig::default(),
        };
        let Some(target_config) =
            rocketmc_world::chunk::io::converter::parse_chunk_config(&target_arg, anvil_default)
        else {
            tracing::error!(
                "Unknown chunk format '{target_arg}'. Expected 'rocket', 'anvil', or 'linear'."
            );
            exit(1);
        };
        let target_format =
            rocketmc_world::chunk::io::converter::RegionFormat::from_config(&target_config);
        let world_dir = exec_dir.join(config.basic.get_world_path());
        info!(
            "Converting world at {} to {} format...",
            world_dir.display(),
            target_format.name()
        );
        match rocketmc_world::chunk::io::converter::convert_world(&world_dir, &target_config, true)
        {
            Ok(stats) => {
                info!(
                    "Converted {} region(s) ({} chunk(s)) to {} format in {}ms",
                    stats.regions_converted,
                    stats.chunks_converted,
                    target_format.name(),
                    time.elapsed().as_millis()
                );
                exit(0);
            }
            Err(err) => {
                tracing::error!("World conversion failed: {err}");
                exit(1);
            }
        }
    }

    banner::log_startup();
    signals::spawn_signal_handler();

    let plugin_loaders: Vec<Arc<dyn PluginLoader>> = vec![Arc::new(WasmPluginLoader::new(
        config.advanced.plugins.verify_signatures,
    ))];

    let rocketmc_server = RocketMcServer::new(
        config.basic,
        config.advanced,
        config.telemetry,
        vanilla_data,
        plugin_loaders,
        true,
    )
    .await
    .unwrap_or_else(|error| {
        tracing::error!("{error}");
        exit(1);
    });
    let plugin_wait_time = rocketmc_server.init_plugins().await;

    let time_elapsed = time.elapsed().saturating_sub(plugin_wait_time);

    info!(
        "Started server; took {}",
        TextComponent::text(format!("{}ms", time_elapsed.as_millis()))
            .color_named(NamedColor::Gold)
            .to_pretty_console()
    );
    banner::log_ready(&rocketmc_server.server.advanced_config);

    rocketmc_server.start().await;

    info!(
        "{}",
        TextComponent::text("The server has stopped.")
            .color_named(NamedColor::Red)
            .to_pretty_console()
    );

    exit(SERVER_EXIT_CODE.load(Ordering::Acquire));
}
