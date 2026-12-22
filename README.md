<div align="center">

# 🚀 RocketMC

**A Minecraft server written in Rust — Java and Bedrock, one binary.**

[![License: GPL v3](https://img.shields.io/badge/license-GPLv3-blue.svg)](LICENSE)

</div>

RocketMC runs Minecraft Java and Bedrock players on a single multi-threaded server, aiming to behave like the
vanilla game while staying fast, configurable and easy to extend with WebAssembly plugins.

![Chunk loading](./assets/rocketmc-chunk-loading.webp)

> [!NOTE]
> **Version 0.9.0 (beta).** RocketMC is close to complete but not finished, so it is not 1.0.0 yet. Java Edition is nearly
> there; Bedrock Edition works but is still catching up. Expect rough edges.

## Fork notice

**RocketMC is a fork of [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin)**, the Minecraft server written in Rust by
Aleksander Medvedev and the Pumpkin contributors. It is a derivative work: the code base started from Pumpkin, was
renamed, and has been modified and extended since (for example the vanilla-parity work on world generation, combat and
mob behaviour, and the WebAssembly plugin API). Much of the code base still originates from Pumpkin.

- RocketMC is **not affiliated with, endorsed by or supported by** the Pumpkin project or its maintainers. Please do not
  report RocketMC problems to them.
- Both projects are licensed under the GNU GPL v3.0. The upstream copyright and license notices are kept, and RocketMC
  as a whole is distributed under the same license (see [License](#license)).
- As GPLv3 section 5(a) requires, this notice states that RocketMC is a **modified version** of the original program,
  and it carries no warranty. To see exactly what differs, compare the source with upstream Pumpkin.
- Minecraft is a trademark of Mojang Studios / Microsoft. RocketMC is not affiliated with Mojang, Microsoft,
  PaperMC or GeyserMC. See [assets/NOTICE.md](assets/NOTICE.md) for third-party data and attribution.

## At a glance

| Area | Status |
| --- | --- |
| Protocol | Java: beta, nearly complete ✅ · Bedrock: beta, still in progress 🚧 (off by default; set `[networking.bedrock] enabled = true`) · encryption, compression, status/ping, Query, MSMP |
| World | loading, saving (Vanilla / Linear / Rocket formats), generation 🚧, lighting, redstone 🚧, liquids, borders, time |
| Players | skins, movement, inventory, hunger, XP, off-hand, advancements 🚧, combat 🚧 |
| Entities | mobs 🚧, animals 🚧, bosses 🚧, villagers (trades, raids, curing), effects, entity AI 🚧 |
| Server | permissions, chat, commands, particles, translations, WASM plugins |
| Proxies | BungeeCord, BungeeGuard, Velocity |

✅ done · 🚧 work in progress

## Design goals

- **Fast** — multi-threaded by default.
- **Vanilla-accurate** — latest Java and Bedrock versions, vanilla mechanics.
- **Safe** — known exploits are blocked out of the box.
- **Configurable** — turn off what you don't need.
- **Extensible** — plugin API built on WebAssembly.

## Getting started

```sh
cargo run --release
```

The server starts in the current directory and creates its config files on first launch.

### Configuration

Configuration is split across two files, both relative to the directory the
server is started from:

| File | Contents |
| --- | --- |
| `rocketmc.toml` | Basic settings: seed, difficulty, gamemode, view of the world (level name), dimensions, online mode (`[online_mode]` with separate `java` / `bedrock` toggles), whitelist, favicon, spawn protection, ... |
| `config/advanced.toml` | Every advanced section: `[networking]`, `[commands]`, `[chat]`, `[pvp]`, `[exploits]`, `[world]`, `[plugins]`, `[telemetry]`, ... |

Both files are created with defaults on first start and missing values are
filled in automatically. An old single-file `rocketmc.toml` is migrated on the
first start after upgrading: the advanced sections are moved to
`config/advanced.toml` and unknown extra keys are kept in `rocketmc.toml`.
The former `[networking.java] online_mode` / `[networking.bedrock] online_mode`
keys are migrated into the basic `[online_mode]` section automatically.

The `[exploits]` section carries PaperMC-style toggles for the known vanilla
duplication and griefing exploits (piston/sand-TNT duplication, headless
pistons, permanent-block breaking, unsafe end-portal teleportation, tripwire-hook
placement, duplicate UUIDs, moving into unloaded chunks, ender-pearl teleports
into unloaded chunks, the invulnerable end-crystal placement, oversized-book
"book ban" limits and username validation). Every option defaults to the
PaperMC default, i.e. exploits disabled and vanilla-behaviour fixes enabled;
each option also accepts its Paper-style kebab-case spelling as an alias.

### Files created at runtime

```
rocketmc.toml               basic configuration
config/advanced.toml        advanced configuration
data/                       ops.json, whitelist.json, banned-players.json, banned-ips.json
logs/                       latest.log + rotated *.log.gz
crash-reports/              crash-YYYY-MM-DD_HH.MM.SS.txt
plugins/                    *.wasm / native plugins, permission_cache.json, plugins/data/<name>/
world/                      level.dat, region/, entities/, poi/, players/, datapacks/, DIM-1/, DIM1/
```

All paths are resolved relative to the current working directory at launch,
not the location of the binary.

## Building and running

You need a Rust toolchain that satisfies `rust-version` in `Cargo.toml` (the repository pins `stable` in
`rust-toolchain.toml`).

```sh
cargo build --release          # binary: target/release/rocketmc
cargo test --workspace         # run the test suite
```

### Docker

The provided `Dockerfile` downloads a prebuilt release binary (`ROCKETMC_TAG` build argument, `nightly` by default) and
runs it as an unprivileged user. `docker-compose.yml` publishes the Java (25565) and Bedrock (19132) ports and mounts a
data directory; `egg-rocketmc.json` is a Pterodactyl egg for panel hosting.

```sh
docker compose up -d
```

## Repository layout

```
modules/     the server, split into focused crates (rocketmc is the binary, rocketmc-core the server)
devtools/    rocketmc-codegen, the generator for the data crate (reads assets/)
assets/      extracted vanilla data, translations and Bedrock mappings
```

## Plugins (WebAssembly)

Plugins are WebAssembly components that talk to the server over a versioned WIT interface (`rocketmc:plugin`, in
`modules/rocketmc-plugin-wit`). They run in a wasmtime sandbox, and every capability beyond pure computation (network,
files, environment, system information, ...) has to be requested in the plugin metadata as a permission and is enforced
by the host. Plugins go into the `plugins/` folder next to the server; the `[plugins]` section of `config/advanced.toml`
controls loading.

The interface exists as two worlds, `rocketmc:plugin@0.1.0` and `rocketmc:plugin@0.2.0` (the async world). The server
loads both. The Rust crate `rocketmc-plugin-api` targets v0.2; any language that can produce a component for the WIT
world can be used. A plugin whose API version does not match the server is rejected at load time.

```rust
use rocketmc_plugin_api::{permissions, register_plugin, Context, Plugin, PluginMetadata};

struct MyPlugin;

impl Plugin for MyPlugin {
    fn new() -> Self {
        MyPlugin
    }

    fn metadata(&self) -> PluginMetadata {
        PluginMetadata {
            name: "my-plugin".into(),
            version: "0.1.0".into(),
            authors: vec!["you".into()],
            description: "An example plugin.".into(),
            dependencies: vec![],
            permissions: vec![permissions::NETWORK_DNS.into()],
        }
    }

    fn on_load(&self, context: Context) -> Result<(), String> {
        let server = context.get_server();
        tracing::info!("loaded on Minecraft {}", server.get_minecraft_version());
        Ok(())
    }
}

register_plugin!(MyPlugin);
```

Add `rocketmc-plugin-api = { path = "modules/rocketmc-plugin-api" }` to a `cdylib` crate and build it for a WebAssembly
component target. Permission constants live in `rocketmc_plugin_api::permissions` (for example `network.dns`,
`network.tcp`, `http.outbound`, `fs.read.data`, `fs.write.data`, `sys.env`, `sys.info`); use the constants instead of
hard-coding the strings. Command nodes can be restricted with `require_permission("...")`. Run `cargo doc -p
rocketmc-plugin-api --open` for the full API reference.

## Known limitations

- **`minecraft:brewing_fuel` component data**: the 26.3 component references
  registry entries (`minecraft:brewing/uses_default`,
  `minecraft:brewing/speed_default`) whose numeric values are not part of the
  extracted data in `assets/`. The known vanilla defaults (20 brews per fuel
  item, 400 ticks per brew, 1.0x speed) are applied for the default entries,
  and inline component values (datapacks, `/give` components, plugins) are
  honored in full. Plugins can still override the fuel power through
  `BrewingStandFuelEvent` and the brew time through `BrewingStartEvent`.
- Player movement is client-authoritative by design; server-side movement
  validation differs from the vanilla server.

## License

- **RocketMC** is free software licensed under the [GNU General Public License v3.0](LICENSE) (GPL-3.0-only is the
  license declared in `Cargo.toml`). You may use, study, share and modify it under those terms; any distributed
  modified version must also be released under the GPLv3 with its source.
- **Plugin API** (`rocketmc-plugin-api`, `rocketmc-plugin-wit`): [MIT](modules/rocketmc-plugin-api/LICENSE-MIT) or
  [Apache-2.0](modules/rocketmc-plugin-api/LICENSE-APACHE), at your option, so plugin authors can pick their own license.
- **Upstream**: derived from [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin) (GPLv3), copyright the Pumpkin
  contributors. RocketMC modifications are copyright the RocketMC contributors.
- **Third-party assets and data** (Mojang data, Geyser Bedrock mappings, conventional tags, ...) keep their own
  licenses and terms: see [assets/NOTICE.md](assets/NOTICE.md). Mojang's data is not covered by the GPL.

RocketMC comes with **no warranty**, to the extent permitted by law.
