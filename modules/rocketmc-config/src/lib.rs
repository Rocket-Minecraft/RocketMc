//! Configuration management and serialization for the `RocketMC` Minecraft server.
#![deny(missing_docs)]
#![deny(clippy::unwrap_used)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use fun::FunConfig;

use logging::LoggingConfig;
use recipe::RecipeConfig;
use rocketmc_util::world_seed::Seed;
use rocketmc_util::{Difficulty, GameMode, PermissionLvl, random};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use std::path::PathBuf;
use std::{fs, num::NonZero, path::Path};
use tracing::{debug, error, warn};

/// Exploit and duplication toggles (PaperMC-style).
pub mod exploits;
/// Fun and experimental configuration options.
pub mod fun;
/// Server logging configuration options.
pub mod logging;
/// Networking and protocol configuration options.
pub mod networking;
/// Plugin management configuration options.
pub mod plugins;
/// Recipe system configuration options.
pub mod recipe;

/// Resource pack configuration options.
pub mod resource_pack;

pub use chat::{AntiSpamConfig, ChatConfig};
pub use commands::{CommandOverride, CommandsConfig};
pub use exploits::{DuplicateUuidConfig, DuplicateUuidMode, ExploitConfig, ItemValidationConfig};
pub use networking::auth::AuthenticationConfig;
pub use networking::bedrock::BedrockConfig;
pub use networking::compression::CompressionConfig;
pub use networking::java::JavaConfig;
pub use networking::lan_broadcast::LANBroadcastConfig;
pub use networking::management::ManagementServerConfig;
pub use networking::packet_limiter::PacketLimiterConfig;
pub use plugins::{PluginOverride, PluginsConfig};
pub use pvp::PVPConfig;
pub use server_links::ServerLinksConfig;
pub use telemetry::TelemetryConfig;
pub use update_checker::UpdateCheckerConfig;

/// Telemetry configuration options.
pub mod telemetry;
/// Update checker configuration options.
pub mod update_checker;

mod commands;

mod chat;
/// Chunk loading and saving configuration options.
pub mod chunk;
/// Lighting engine configuration options.
pub mod lighting;
/// Operator permission level configuration options.
pub mod op;

mod advancement;
mod player_data;
mod pvp;
mod server_links;
/// Whitelist configuration options.
pub mod whitelist;
/// World generation and dimension configuration options.
pub mod world;

use advancement::AdvancementConfig;
use networking::NetworkingConfig;
use player_data::PlayerDataConfig;
use resource_pack::ResourcePackConfig;
use world::LevelConfig;

/// Name of the directory that stores the advanced configuration file,
/// relative to the directory the server runs from.
pub const ADVANCED_CONFIG_DIR_NAME: &str = "config";

/// File name of the advanced configuration inside [`ADVANCED_CONFIG_DIR_NAME`].
pub const ADVANCED_CONFIG_FILE_NAME: &str = "advanced.toml";

/// Root configuration container for `RocketMC` server settings.
#[derive(Deserialize, Serialize, Default)]
#[serde(default)]
pub struct RocketMcConfig {
    /// Core basic configuration settings.
    #[serde(flatten)]
    pub basic: BasicConfiguration,
    /// Advanced and feature-specific configuration settings.
    #[serde(flatten)]
    pub advanced: AdvancedConfiguration,
    /// Anonymous telemetry configuration settings.
    #[serde(default)]
    pub telemetry: TelemetryConfig,
}

impl LoadConfiguration for RocketMcConfig {
    fn get_path() -> &'static Path {
        Path::new("rocketmc.toml")
    }

    /// Loads the configuration from the split file layout.
    ///
    /// - `rocketmc.toml` (in `config_dir`) holds the basic settings only.
    /// - `<config_dir>/<ADVANCED_CONFIG_DIR_NAME>/<ADVANCED_CONFIG_FILE_NAME>`
    ///   holds every advanced section plus the `telemetry` section.
    ///
    /// An old single-file `rocketmc.toml` that still contains advanced
    /// sections is migrated automatically: those sections are moved to the
    /// advanced file and the root file is rewritten with only the basic
    /// keys. Unknown extra keys are always preserved in the root file.
    ///
    /// Overlay order for the advanced file is `defaults < advanced file <
    /// root file`, so a section an admin re-adds to `rocketmc.toml` by hand
    /// still takes effect.
    #[expect(clippy::print_stdout)]
    fn load(config_dir: &Path) -> Self {
        if !config_dir.exists() {
            debug!("creating new config root folder");
            let _ = fs::create_dir(config_dir);
        }

        let advanced_dir = config_dir.join(ADVANCED_CONFIG_DIR_NAME);
        if !advanced_dir.exists() {
            debug!("creating advanced config folder");
            let _ = fs::create_dir_all(&advanced_dir);
        }

        let root_path = config_dir.join(Self::get_path());
        let advanced_path = advanced_dir.join(ADVANCED_CONFIG_FILE_NAME);

        // Parse the root file. On a read/parse failure fall back to defaults
        // without touching anything on disk, matching the old single-file
        // behavior.
        let root_table: toml::Table = if root_path.exists() {
            match fs::read_to_string(&root_path)
                .map_err(|err| err.to_string())
                .and_then(|content| toml::from_str(&content).map_err(|err| err.to_string()))
            {
                Ok(table) => table,
                Err(err) => {
                    error!(
                        "Couldn't load configuration file at {}. Reason: {err}. Using default config.",
                        root_path.display()
                    );
                    return Self::default();
                }
            }
        } else {
            toml::Table::new()
        };

        let (default_advanced_table, advanced_keys) = advanced_sections();

        // Split the root table: known advanced sections migrate to the
        // advanced file, everything else (including unknown keys) stays.
        let mut root_basic = toml::Table::new();
        let mut migrated_advanced = toml::Table::new();
        for (key, value) in root_table {
            if advanced_keys.contains(&key) {
                migrated_advanced.insert(key, value);
            } else {
                root_basic.insert(key, value);
            }
        }
        let migrated = !migrated_advanced.is_empty();

        // --- Advanced file ---
        let mut advanced_file_table: toml::Table = if advanced_path.exists() {
            match fs::read_to_string(&advanced_path)
                .map_err(|err| err.to_string())
                .and_then(|content| toml::from_str(&content).map_err(|err| err.to_string()))
            {
                Ok(table) => table,
                Err(err) => {
                    error!(
                        "Couldn't load advanced configuration file at {}. Reason: {err}. Using default config.",
                        advanced_path.display()
                    );
                    toml::Table::new()
                }
            }
        } else {
            toml::Table::new()
        };

        // Migrate the legacy per-edition `online_mode` keys from the advanced
        // `[networking.java]` / `[networking.bedrock]` sections into the basic
        // `[online_mode]` section of `rocketmc.toml`. An `[online_mode]`
        // section that the admin already wrote into the root file always wins.
        let root_java = take_legacy_online_mode(&mut migrated_advanced, "java");
        let root_bedrock = take_legacy_online_mode(&mut migrated_advanced, "bedrock");
        let file_java = take_legacy_online_mode(&mut advanced_file_table, "java");
        let file_bedrock = take_legacy_online_mode(&mut advanced_file_table, "bedrock");
        let stripped_advanced_file = file_java.is_some()
            || file_bedrock.is_some()
            || root_java.is_some()
            || root_bedrock.is_some();
        let legacy_java = root_java.or(file_java);
        let legacy_bedrock = root_bedrock.or(file_bedrock);
        if !(legacy_java.is_none() && legacy_bedrock.is_none())
            && !root_basic.contains_key("online_mode")
        {
            let mut section = toml::Table::new();
            if let Some(java) = legacy_java {
                section.insert("java".to_string(), toml::Value::Boolean(java));
            }
            if let Some(bedrock) = legacy_bedrock {
                section.insert("bedrock".to_string(), toml::Value::Boolean(bedrock));
            }
            root_basic.insert("online_mode".to_string(), toml::Value::Table(section));
        }

        let (advanced_with_file, advanced_file_changed) = Self::merge_toml_values(
            toml::Value::Table(default_advanced_table),
            toml::Value::Table(advanced_file_table),
        );
        // The root file only overrides when it actually carries advanced
        // sections; merging against an empty table would always flag a
        // change because every base key would be "missing".
        let (advanced_merged, advanced_root_changed) = if migrated_advanced.is_empty() {
            (advanced_with_file, false)
        } else {
            Self::merge_toml_values(
                advanced_with_file,
                toml::Value::Table(migrated_advanced.clone()),
            )
        };
        let advanced_changed =
            advanced_file_changed || advanced_root_changed || migrated || stripped_advanced_file;

        let advanced_table = match advanced_merged {
            toml::Value::Table(table) => table,
            _ => toml::Table::new(),
        };

        let mut advanced_write_ok = true;
        if advanced_changed {
            match toml::to_string(&toml::Value::Table(advanced_table.clone())) {
                Ok(advanced_str) => {
                    if let Err(err) = fs::write(&advanced_path, &advanced_str) {
                        warn!(
                            "Couldn't write advanced config to {}. Reason: {}",
                            advanced_path.display(),
                            err
                        );
                        advanced_write_ok = false;
                    }
                    if migrated {
                        println!(
                            "rocketmc.toml contained advanced sections. They were moved to {}.",
                            advanced_path.display()
                        );
                    }
                }
                Err(err) => {
                    warn!("Couldn't serialize advanced config. Reason: {err}");
                    advanced_write_ok = false;
                }
            }
        }

        // --- Root file ---
        let default_basic_table = match toml::Value::try_from(BasicConfiguration::default()) {
            Ok(toml::Value::Table(table)) => table,
            _ => toml::Table::new(),
        };
        let (basic_merged, basic_changed) = Self::merge_toml_values(
            toml::Value::Table(default_basic_table),
            toml::Value::Table(root_basic),
        );
        let basic_table = match basic_merged {
            toml::Value::Table(table) => table,
            _ => toml::Table::new(),
        };

        // Only rewrite the root file once the advanced sections are safely
        // on disk; otherwise a failed write would silently drop them.
        if (basic_changed || (migrated && advanced_write_ok))
            && let Ok(basic_str) = toml::to_string(&toml::Value::Table(basic_table.clone()))
            && let Err(err) = fs::write(&root_path, &basic_str)
        {
            warn!(
                "Couldn't write default config to {}. Reason: {}",
                root_path.display(),
                err
            );
        }

        // `AdvancedConfiguration` ignores the unknown `telemetry` field,
        // which is deserialized separately below.
        let advanced = toml::Value::Table(advanced_table.clone())
            .try_into()
            .unwrap_or_else(|_| AdvancedConfiguration::default());
        let telemetry = advanced_table
            .get("telemetry")
            .cloned()
            .and_then(|value| TelemetryConfig::deserialize(value).ok())
            .unwrap_or_else(TelemetryConfig::default);

        let config = Self {
            basic: toml::Value::Table(basic_table)
                .try_into()
                .unwrap_or_else(|_| BasicConfiguration::default()),
            advanced,
            telemetry,
        };
        config.validate();
        config
    }

    fn validate(&self) {
        self.basic.validate();
        self.advanced.validate();
        self.telemetry.validate();

        let Some(min_vd) = NonZero::new(2) else {
            return;
        };
        let Some(max_vd) = NonZero::new(64) else {
            return;
        };

        // Validate Java
        assert!(
            self.advanced.networking.java.keep_alive_time > 0,
            "Java Keep alive time must be greater than 0"
        );
        assert!(
            self.advanced.networking.java.view_distance >= min_vd,
            "Java View distance must be at least 2"
        );
        assert!(
            self.advanced.networking.java.view_distance <= max_vd,
            "Java View distance must be less than 64"
        );
        if self.basic.online_mode.java {
            assert!(
                self.advanced.networking.java.encryption,
                "When online mode (java) is enabled, encryption must be enabled"
            );
        }

        // Validate Bedrock
        assert!(
            self.advanced.networking.bedrock.view_distance >= min_vd,
            "Bedrock View distance must be at least 2"
        );
        assert!(
            self.advanced.networking.bedrock.view_distance <= max_vd,
            "Bedrock View distance must be less than 64"
        );
        if self.basic.allow_chat_reports {
            assert!(
                self.basic.online_mode.java,
                "When allow_chat_reports is enabled, online_mode.java must be enabled"
            );
        }
    }
}

/// Removes a legacy `online_mode` key from an advanced networking section
/// (for example `[networking.java]`) of `table`, returning the value it held.
fn take_legacy_online_mode(table: &mut toml::Table, edition: &str) -> Option<bool> {
    let networking = table.get_mut("networking")?.as_table_mut()?;
    let section = networking.get_mut(edition)?.as_table_mut()?;
    match section.remove("online_mode")? {
        toml::Value::Boolean(value) => Some(value),
        other => {
            warn!("Ignoring invalid legacy {edition} online_mode value: {other}");
            None
        }
    }
}

/// Builds the default advanced-configuration table (including the
/// `telemetry` section) and the set of top-level keys that belong in the
/// advanced file rather than the root `rocketmc.toml`.
fn advanced_sections() -> (toml::Table, Vec<String>) {
    let mut table = match toml::Value::try_from(AdvancedConfiguration::default()) {
        Ok(toml::Value::Table(table)) => table,
        _ => toml::Table::new(),
    };
    let mut keys: Vec<String> = table.keys().cloned().collect();
    if let Ok(telemetry) = toml::Value::try_from(TelemetryConfig::default()) {
        table.insert("telemetry".to_string(), telemetry);
        keys.push("telemetry".to_string());
    }
    (table, keys)
}

/// Advanced configuration for optional and feature-specific server settings.
///
/// Allows enabling/disabling features, customizing behaviour, and
/// tweaking performance or experimental options.
///
/// `Important`: The configuration should match vanilla by default.
#[derive(Deserialize, Serialize, Default)]
#[serde(default)]
pub struct AdvancedConfiguration {
    /// Logging-related configuration such as log levels and output behaviour.
    pub logging: LoggingConfig,
    /// Resource pack configuration, including enforcement and pack metadata.
    pub resource_pack: ResourcePackConfig,
    /// World and level-related settings beyond basic configuration.
    pub world: LevelConfig,
    /// Networking-related features such as compression, authentication, and LAN broadcast.
    pub networking: NetworkingConfig,
    /// Command system configuration, including availability and permissions.
    pub commands: CommandsConfig,
    /// Chat-related features such as formatting, filtering, and message behaviour.
    pub chat: ChatConfig,
    /// Player-vs-player rules and mechanics.
    pub pvp: PVPConfig,
    /// Exploit and duplication toggles (PaperMC-style).
    pub exploits: ExploitConfig,
    /// Server links configuration exposed to clients.
    pub server_links: ServerLinksConfig,
    /// Persistent player data handling and storage behaviour.
    pub player_data: PlayerDataConfig,
    /// Optional fun and experimental features.
    pub fun: FunConfig,
    /// Recipe-related configuration.
    pub recipe: RecipeConfig,
    /// Plugin-related configuration.
    pub plugins: PluginsConfig,
    /// Advancement configuration
    pub advancement: AdvancementConfig,
    /// Update checker configuration.
    pub update_checker: UpdateCheckerConfig,
}

/// Online-mode (player authentication) settings, with a separate switch per
/// client edition.
///
/// These options live in the basic `rocketmc.toml` so that the Java and
/// Bedrock editions can each be toggled between online and offline mode
/// independently.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct OnlineModeConfig {
    /// Whether Java Edition clients must authenticate with the Mojang session
    /// servers (online mode). When disabled, any username may join without a
    /// valid Mojang account.
    pub java: bool,
    /// Whether Bedrock Edition clients must sign in with Xbox Live (online
    /// mode). When disabled, unverified login chains are accepted.
    pub bedrock: bool,
}

impl Default for OnlineModeConfig {
    fn default() -> Self {
        Self {
            java: true,
            bedrock: true,
        }
    }
}

/// Basic configuration for core server settings.
///
/// Covers edition support, world, networking, gameplay rules, and security options.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct BasicConfiguration {
    /// The seed for the world generation.
    pub seed: Seed,
    /// The default game difficulty.
    pub default_difficulty: Difficulty,
    /// The op level assigned by the /op command.
    pub op_permission_level: PermissionLvl,
    /// Whether the Nether dimension is enabled.
    pub allow_nether: bool,
    /// Whether the End dimension is enabled.
    pub allow_end: bool,
    /// Whether the server is in hardcore mode.
    pub hardcore: bool,
    /// Online mode (authentication) settings, separate per client edition.
    pub online_mode: OnlineModeConfig,
    /// The server's ticks per second.
    pub tps: f32,
    /// The default gamemode for players.
    pub default_gamemode: GameMode,
    /// If the server forces the gamemode on-join.
    pub force_gamemode: bool,
    /// Whether to remove IPs from logs or not.
    pub scrub_ips: bool,
    /// Whether to use a server favicon.
    pub use_favicon: bool,
    /// Path to optional server favicon.
    pub favicon_path: Option<String>,
    /// The default level name
    pub default_level_name: String,
    /// Whether chat messages should be signed or not.
    pub allow_chat_reports: bool,
    /// Whether to enable the whitelist.
    pub white_list: bool,
    /// Whether to enforce the whitelist.
    pub enforce_whitelist: bool,
    /// Whether this server accepts incoming transfers from other servers.
    #[serde(alias = "accepts-transfers", alias = "accepts_transfers")]
    pub accepts_transfers: bool,
    /// The radius of the spawn protection area around the world spawn point.
    /// Players without operator privileges cannot break or place blocks within this radius.
    /// Set to 0 to disable spawn protection.
    pub spawn_protection: u32,
}

impl Default for BasicConfiguration {
    fn default() -> Self {
        Self {
            seed: Seed(random::get_seed()),
            default_difficulty: Difficulty::Normal,
            op_permission_level: PermissionLvl::Four,
            allow_nether: true,
            allow_end: true,
            hardcore: false,
            online_mode: OnlineModeConfig::default(),
            tps: 20.0,
            default_gamemode: GameMode::Survival,
            force_gamemode: false,
            scrub_ips: true,
            use_favicon: true,
            favicon_path: None,
            default_level_name: "world".to_string(),
            allow_chat_reports: false,
            white_list: false,
            enforce_whitelist: false,
            accepts_transfers: true,
            spawn_protection: 16,
        }
    }
}

impl BasicConfiguration {
    /// Returns the path to the server's default world folder.
    #[must_use]
    pub fn get_world_path(&self) -> PathBuf {
        PathBuf::from(&self.default_level_name)
    }

    /// Validates basic configuration options.
    pub const fn validate(&self) {}
}

impl AdvancedConfiguration {
    /// Validates advanced configuration options.
    pub const fn validate(&self) {
        //self.resource_pack.validate();
    }
}

/// Trait for loading and validating configuration from a TOML file.
///
/// Provides default implementations for loading, merging with defaults,
/// and writing missing values back to disk. Also requires validation logic.
pub trait LoadConfiguration {
    /// Load configuration from the given directory.
    ///
    /// Creates the directory if it doesn't exist, reads the TOML file,
    /// merges it with defaults, writes missing fields, and validates the result.
    #[must_use]
    // NOTE: Logger may not be ready.
    #[expect(clippy::print_stdout)]
    fn load(config_dir: &Path) -> Self
    where
        Self: Sized + Default + Serialize + DeserializeOwned,
    {
        if !config_dir.exists() {
            debug!("creating new config root folder");
            let _ = fs::create_dir(config_dir);
        }

        let path = config_dir.join(Self::get_path());

        let config = if path.exists() {
            let file_content = match fs::read_to_string(&path) {
                Ok(content) => content,
                Err(err) => {
                    error!(
                        "Couldn't read configuration file at {}: {err}",
                        path.display()
                    );
                    return Self::default();
                }
            };

            let parsed_toml_value: toml::Value = match toml::from_str(&file_content) {
                Ok(val) => val,
                Err(err) => {
                    error!(
                        "Couldn't parse TOML at {}. Reason: {err}. Using default config.",
                        path.display()
                    );
                    return Self::default();
                }
            };

            let (merged_config, changed) = Self::merge_with_default_toml(parsed_toml_value);

            if changed {
                let file_name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |f| f.to_string_lossy().into_owned(),
                );
                println!(
                    "{file_name} changed because values were missing. The missing values were filled with default values."
                );
                match toml::to_string(&merged_config) {
                    Ok(toml_str) => {
                        if let Err(err) = fs::write(&path, toml_str) {
                            warn!(
                                "Couldn't write merged config to {}. Reason: {}",
                                path.display(),
                                err
                            );
                        }
                    }
                    Err(err) => {
                        warn!(
                            "Couldn't serialize merged config for {}. Reason: {}",
                            path.display(),
                            err
                        );
                    }
                }
            }

            merged_config
        } else {
            let content = Self::default();
            match toml::to_string(&content) {
                Ok(toml_str) => {
                    if let Err(err) = fs::write(&path, toml_str) {
                        warn!(
                            "Couldn't write default config to {:?}. Reason: {}",
                            path.display(),
                            err
                        );
                    }
                }
                Err(err) => {
                    warn!(
                        "Couldn't serialize default config for {:?}. Reason: {}",
                        path.display(),
                        err
                    );
                }
            }

            content
        };

        config.validate();
        config
    }

    /// Merge a parsed TOML value with the default configuration.
    ///
    /// Returns the merged configuration and a flag indicating if any values were filled.
    #[must_use]
    fn merge_with_default_toml(parsed_toml: toml::Value) -> (Self, bool)
    where
        Self: Sized + Default + Serialize + DeserializeOwned,
    {
        let default_config = Self::default();

        let Ok(default_toml_value) = toml::Value::try_from(&default_config) else {
            return (default_config, false);
        };

        let (merged_value, changed) = Self::merge_toml_values(default_toml_value, parsed_toml);

        let config = merged_value.try_into().unwrap_or_else(|_| Self::default());

        (config, changed)
    }

    /// Merge two TOML values recursively.
    ///
    /// Base is treated as default; overlay overwrites values.
    #[must_use]
    fn merge_toml_values(base: toml::Value, overlay: toml::Value) -> (toml::Value, bool) {
        match (base, overlay) {
            (toml::Value::Table(mut base_table), toml::Value::Table(overlay_table)) => {
                let mut changed = false;

                for key in base_table.keys() {
                    if !overlay_table.contains_key(key) {
                        changed = true;
                        break;
                    }
                }

                for (key, overlay_value) in overlay_table {
                    if let Some(base_value) = base_table.get(&key).cloned() {
                        let (merged_value, value_changed) =
                            Self::merge_toml_values(base_value, overlay_value);
                        base_table.insert(key, merged_value);
                        if value_changed {
                            changed = true;
                        }
                    } else {
                        base_table.insert(key, overlay_value);
                    }
                }
                (toml::Value::Table(base_table), changed)
            }
            (_, overlay) => (overlay, false),
        }
    }

    /// Returns the path to the configuration file relative to the config directory.
    fn get_path() -> &'static Path;

    /// Validates the configuration after loading or merging.
    fn validate(&self);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use toml::from_str;

    use super::{
        ADVANCED_CONFIG_DIR_NAME, ADVANCED_CONFIG_FILE_NAME, BasicConfiguration, RocketMcConfig,
    };
    use crate::LoadConfiguration;

    #[test]
    fn accepts_transfers_defaults_to_true() {
        let config: BasicConfiguration = BasicConfiguration::default();
        assert!(config.accepts_transfers);
    }

    #[test]
    fn accepts_transfers_reads_vanilla_aliases() {
        let config: BasicConfiguration = from_str("accepts-transfers = false").unwrap();
        assert!(!config.accepts_transfers);

        let config: BasicConfiguration = from_str("accepts_transfers = false").unwrap();
        assert!(!config.accepts_transfers);
    }

    fn temp_config_dir() -> PathBuf {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("rocketmc-config-test-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn advanced_file(dir: &PathBuf) -> PathBuf {
        dir.join(ADVANCED_CONFIG_DIR_NAME)
            .join(ADVANCED_CONFIG_FILE_NAME)
    }

    #[test]
    fn fresh_install_creates_basic_and_advanced_files() {
        let dir = temp_config_dir();
        let config = RocketMcConfig::load(&dir);

        let root_path = dir.join("rocketmc.toml");
        assert!(root_path.exists());
        assert!(advanced_file(&dir).exists());

        let root = std::fs::read_to_string(&root_path).unwrap();
        let advanced = std::fs::read_to_string(advanced_file(&dir)).unwrap();
        assert!(root.contains("tps"));
        assert!(!root.contains("[networking"));
        assert!(!root.contains("[telemetry]"));
        assert!(advanced.contains("[networking.java]"));
        assert!(advanced.contains("[telemetry]"));

        assert_eq!(config.basic.tps, 20.0);
        assert!(config.advanced.fun.april_fools);
        assert!(!config.telemetry.enabled);
    }

    #[test]
    fn old_single_file_migrates_without_losing_values() {
        let dir = temp_config_dir();
        let old =
            "tps = 18.5\n\n[fun]\napril_fools = false\n\n[networking.java]\nview_distance = 10\n";
        std::fs::write(dir.join("rocketmc.toml"), old).unwrap();

        let config = RocketMcConfig::load(&dir);

        let root = std::fs::read_to_string(dir.join("rocketmc.toml")).unwrap();
        let advanced = std::fs::read_to_string(advanced_file(&dir)).unwrap();
        assert_eq!(config.basic.tps, 18.5);
        assert!(!config.advanced.fun.april_fools);
        assert_eq!(config.advanced.networking.java.view_distance.get(), 10);

        assert!(!root.contains("[fun]"));
        assert!(!root.contains("[networking"));
        assert!(root.contains("tps = 18.5"));
        assert!(advanced.contains("[fun]"));
        assert!(advanced.contains("view_distance = 10"));
    }

    #[test]
    fn unknown_keys_stay_in_root_file() {
        let dir = temp_config_dir();
        let old = "[my_plugin]\nkey = \"value\"\n\n[fun]\napril_fools = false\n";
        std::fs::write(dir.join("rocketmc.toml"), old).unwrap();

        let _config = RocketMcConfig::load(&dir);

        let root = std::fs::read_to_string(dir.join("rocketmc.toml")).unwrap();
        assert!(root.contains("[my_plugin]"));
        assert!(root.contains("key = \"value\""));
    }

    #[test]
    fn root_advanced_sections_override_advanced_file() {
        let dir = temp_config_dir();
        std::fs::create_dir_all(dir.join(ADVANCED_CONFIG_DIR_NAME)).unwrap();
        std::fs::write(advanced_file(&dir), "[fun]\napril_fools = true\n").unwrap();
        std::fs::write(dir.join("rocketmc.toml"), "[fun]\napril_fools = false\n").unwrap();

        let config = RocketMcConfig::load(&dir);

        assert!(!config.advanced.fun.april_fools);
        let advanced = std::fs::read_to_string(advanced_file(&dir)).unwrap();
        assert!(advanced.contains("april_fools = false"));
    }

    #[test]
    fn second_load_does_not_rewrite_files() {
        let dir = temp_config_dir();
        let _config = RocketMcConfig::load(&dir);

        let advanced_path = advanced_file(&dir);
        let advanced_before = std::fs::read_to_string(&advanced_path).unwrap();
        let commented = format!("# admin comment\n{advanced_before}");
        std::fs::write(&advanced_path, &commented).unwrap();

        let _config = RocketMcConfig::load(&dir);

        let advanced_after = std::fs::read_to_string(&advanced_path).unwrap();
        assert_eq!(advanced_after, commented);
    }

    #[test]
    fn fresh_install_writes_online_mode_section() {
        let dir = temp_config_dir();
        let config = RocketMcConfig::load(&dir);

        let root = std::fs::read_to_string(dir.join("rocketmc.toml")).unwrap();
        assert!(root.contains("[online_mode]"));
        assert!(root.contains("java = true"));
        assert!(root.contains("bedrock = true"));
        assert!(config.basic.online_mode.java);
        assert!(config.basic.online_mode.bedrock);

        let advanced = std::fs::read_to_string(advanced_file(&dir)).unwrap();
        assert!(!advanced.contains("online_mode"));
    }

    #[test]
    fn online_mode_sections_are_independent() {
        let config: BasicConfiguration =
            from_str("[online_mode]\njava = false\nbedrock = true").unwrap();
        assert!(!config.online_mode.java);
        assert!(config.online_mode.bedrock);

        let config: BasicConfiguration =
            from_str("[online_mode]\njava = true\nbedrock = false").unwrap();
        assert!(config.online_mode.java);
        assert!(!config.online_mode.bedrock);
    }

    #[test]
    fn legacy_advanced_online_mode_migrates_to_basic() {
        let dir = temp_config_dir();
        std::fs::create_dir_all(dir.join(ADVANCED_CONFIG_DIR_NAME)).unwrap();
        std::fs::write(
            advanced_file(&dir),
            "[networking.java]\nonline_mode = false\nview_distance = 8\n",
        )
        .unwrap();

        let config = RocketMcConfig::load(&dir);

        assert!(!config.basic.online_mode.java);
        assert!(config.basic.online_mode.bedrock);
        assert_eq!(config.advanced.networking.java.view_distance.get(), 8);

        let root = std::fs::read_to_string(dir.join("rocketmc.toml")).unwrap();
        assert!(root.contains("[online_mode]"));
        assert!(root.contains("java = false"));
        let advanced = std::fs::read_to_string(advanced_file(&dir)).unwrap();
        assert!(!advanced.contains("online_mode"));
    }

    #[test]
    fn legacy_root_file_online_mode_migrates_to_basic() {
        let dir = temp_config_dir();
        std::fs::write(
            dir.join("rocketmc.toml"),
            "[networking.bedrock]\nonline_mode = false\n",
        )
        .unwrap();

        let config = RocketMcConfig::load(&dir);

        assert!(config.basic.online_mode.java);
        assert!(!config.basic.online_mode.bedrock);

        let root = std::fs::read_to_string(dir.join("rocketmc.toml")).unwrap();
        assert!(root.contains("[online_mode]"));
        assert!(root.contains("bedrock = false"));
        assert!(!root.contains("[networking"));
    }

    #[test]
    fn basic_online_mode_wins_over_legacy_advanced() {
        let dir = temp_config_dir();
        std::fs::create_dir_all(dir.join(ADVANCED_CONFIG_DIR_NAME)).unwrap();
        std::fs::write(
            advanced_file(&dir),
            "[networking.java]\nonline_mode = false\n",
        )
        .unwrap();
        std::fs::write(dir.join("rocketmc.toml"), "[online_mode]\njava = true\n").unwrap();

        let config = RocketMcConfig::load(&dir);

        assert!(config.basic.online_mode.java);
        // The stale key is cleaned out of the advanced file either way.
        let advanced = std::fs::read_to_string(advanced_file(&dir)).unwrap();
        assert!(!advanced.contains("online_mode"));
    }
}
