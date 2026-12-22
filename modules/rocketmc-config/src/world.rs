use serde::{Deserialize, Deserializer, Serialize};

use crate::{chunk::ChunkConfig, lighting::LightingEngineConfig};

/// Configuration for world and level-specific settings.
///
/// Currently, it includes chunk-related options; more settings may be added later.
#[derive(Deserialize, Serialize, Clone)]
pub struct LevelConfig {
    /// World preset used when creating a NEW world (has no effect on existing
    /// worlds). One of: `minecraft:normal`, `minecraft:flat`,
    /// `minecraft:large_biomes`, `minecraft:amplified`,
    /// `minecraft:single_biome_surface`, `minecraft:flat_all_dimensions`,
    /// `minecraft:debug_all_block_states`.
    #[serde(default = "default_level_type")]
    pub level_type: String,
    /// Configuration for chunk behaviour and management.
    pub chunk: ChunkConfig,
    /// Configuration for lighting engine propagation mode.
    #[serde(default)]
    pub lighting: LightingEngineConfig,
    /// Number of ticks between autosave checks. If 0, autosave is disabled.
    #[serde(default = "default_autosave_ticks")]
    pub autosave_ticks: u64,
    /// Margins for ticking entities in parallel islands.
    #[serde(default)]
    pub entity_islands: EntityIslandsConfig,
    /// Most primed TNT entities allowed to detonate in one world tick. TNT beyond the limit
    /// keeps its spent fuse and detonates on a following tick, so a huge chain reaction is
    /// spread over several ticks instead of freezing one (like Paper's `max-tnt-per-tick`).
    /// Set to 0 for no limit.
    #[serde(default = "default_max_tnt_explosions_per_tick")]
    pub max_tnt_explosions_per_tick: u32,
    /// Wall-clock budget, in milliseconds, for primed-TNT detonations in one world tick.
    /// Once the explosions already run this tick have used it up, remaining TNT keeps its
    /// spent fuse and detonates on a following tick. At least one TNT always detonates per
    /// tick so a chain reaction can never stall. Unlike `max_tnt_explosions_per_tick` this
    /// adapts to how expensive each blast is (terrain depth, entity count, hardware).
    /// Set to 0 for no time limit.
    #[serde(default = "default_max_tnt_explosion_time_ms")]
    pub max_tnt_explosion_time_ms: u32,
    /// Number of changed blocks in a chunk section above which the server
    /// switches from `CMultiBlockUpdate` entries to a full chunk re-send.
    /// `CMultiBlockUpdate` entries are only a few bytes each, so this
    /// threshold can be set much higher than a naive byte-budget analysis
    /// would suggest.  512 is a good default; lower it only if profiling
    /// shows the multi-block update serialization dominates tick time.
    #[serde(default = "default_chunk_resend_threshold")]
    pub chunk_resend_threshold: u32,
    // TODO: More options
}

/// Safety margins for ticking entities in parallel islands. Lower values tick more entities in
/// parallel but can let interactions run out of tick order.
#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(default)]
pub struct EntityIslandsConfig {
    /// Blocks an entity whose tick is not audited can reach beyond its follow range.
    #[serde(deserialize_with = "EntityIslandsConfig::deserialize_unaudited_reach")]
    pub unaudited_reach: f64,
    /// Blocks a hit from such an entity can throw an audited one in a tick. Raise it for TNT
    /// cannons.
    #[serde(deserialize_with = "EntityIslandsConfig::deserialize_knockback_reach")]
    pub knockback_reach: f64,
}

impl EntityIslandsConfig {
    fn deserialize_unaudited_reach<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<f64, D::Error> {
        deserialize_margin(deserializer, Self::default().unaudited_reach)
    }

    fn deserialize_knockback_reach<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<f64, D::Error> {
        deserialize_margin(deserializer, Self::default().knockback_reach)
    }
}

fn deserialize_margin<'de, D: Deserializer<'de>>(
    deserializer: D,
    fallback: f64,
) -> Result<f64, D::Error> {
    let value = f64::deserialize(deserializer)?;
    Ok(if value.is_finite() {
        value.max(0.0)
    } else {
        fallback
    })
}

impl Default for EntityIslandsConfig {
    fn default() -> Self {
        Self {
            unaudited_reach: 16.0,
            knockback_reach: 4.0,
        }
    }
}

const fn default_autosave_ticks() -> u64 {
    6000 // Default to 5 minutes at 20 TPS
}

const fn default_max_tnt_explosions_per_tick() -> u32 {
    100
}

const fn default_max_tnt_explosion_time_ms() -> u32 {
    // Leaves roughly 30 ms of the 50 ms tick for everything else.
    20
}

const fn default_chunk_resend_threshold() -> u32 {
    // `CMultiBlockUpdate` entries are only a few bytes each, so the crossover
    // to a full chunk re-send is much higher than a naive byte-budget analysis
    // would suggest.  512 is the agreed default; lower it only after profiling.
    512
}

impl Default for LevelConfig {
    fn default() -> Self {
        Self {
            level_type: default_level_type(),
            chunk: ChunkConfig::default(),
            lighting: LightingEngineConfig::default(),
            autosave_ticks: default_autosave_ticks(),
            entity_islands: EntityIslandsConfig::default(),
            max_tnt_explosions_per_tick: default_max_tnt_explosions_per_tick(),
            max_tnt_explosion_time_ms: default_max_tnt_explosion_time_ms(),
            chunk_resend_threshold: default_chunk_resend_threshold(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_level_config_enables_autosave() {
        assert_eq!(LevelConfig::default().autosave_ticks, 6000);
    }

    #[test]
    fn generated_config_round_trip_keeps_autosave_enabled() {
        let generated = toml::to_string(&LevelConfig::default()).unwrap();
        let reloaded: LevelConfig = toml::from_str(&generated).unwrap();
        assert_eq!(reloaded.autosave_ticks, 6000);
    }

    #[test]
    fn an_explicit_zero_still_disables_autosave() {
        let disabled = LevelConfig {
            autosave_ticks: 0,
            ..LevelConfig::default()
        };
        let generated = toml::to_string(&disabled).unwrap();
        let reloaded: LevelConfig = toml::from_str(&generated).unwrap();
        assert_eq!(reloaded.autosave_ticks, 0);
    }

    #[test]
    fn tnt_explosion_time_budget_defaults_to_20ms() {
        assert_eq!(LevelConfig::default().max_tnt_explosion_time_ms, 20);
    }

    #[test]
    fn chunk_resend_threshold_defaults_to_512() {
        assert_eq!(LevelConfig::default().chunk_resend_threshold, 512);
    }

    #[test]
    fn chunk_resend_threshold_round_trips() {
        let cfg = LevelConfig {
            chunk_resend_threshold: 128,
            ..LevelConfig::default()
        };
        let generated = toml::to_string(&cfg).unwrap();
        let reloaded: LevelConfig = toml::from_str(&generated).unwrap();
        assert_eq!(reloaded.chunk_resend_threshold, 128);
    }
}

#[must_use]
fn default_level_type() -> String {
    "minecraft:normal".to_string()
}
