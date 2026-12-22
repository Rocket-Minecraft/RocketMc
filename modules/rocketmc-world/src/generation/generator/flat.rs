use super::FlatLayer;
use crate::chunk_system::StagedChunkEnum;
use crate::generation::Seed;
use crate::generation::positions::chunk_pos::{start_block_x, start_block_z};
use crate::generation::proto_chunk::ProtoChunk;
use rocketmc_data::Block;
use rocketmc_data::dimension::Dimension;

pub struct FlatGenerator {
    pub seed: u64,
    pub dimension: Dimension,
    pub layers: Vec<FlatLayer>,
    pub biome: String,
    /// Whether the flat preset enables feature decoration (trees, ores, ...),
    /// e.g. the `minecraft:overworld` flat preset. When true the feature stage
    /// runs the full decoration pipeline in addition to structure pieces.
    pub features: bool,
    /// Structure placement context for superflat worlds: a `VanillaGenerator`
    /// configured with the flat biome as a fixed biome source and the flat
    /// preset's structure overrides, used to place structures such as villages
    /// and strongholds. `None` when the flat preset requests no structures.
    pub structure_context: Option<std::sync::Arc<super::VanillaGenerator>>,
}

impl FlatGenerator {
    #[must_use]
    pub const fn new(
        seed: Seed,
        dimension: Dimension,
        layers: Vec<FlatLayer>,
        biome: String,
    ) -> Self {
        Self {
            seed: seed.0,
            dimension,
            layers,
            biome,
            features: false,
            structure_context: None,
        }
    }

    /// Creates a flat generator that also places structures (villages,
    /// strongholds, ...) when the flat preset requests them via
    /// `structure_overrides`, matching vanilla superflat behaviour.
    #[must_use]
    pub fn new_with_structures(
        seed: Seed,
        dimension: Dimension,
        layers: Vec<FlatLayer>,
        biome: String,
        features: bool,
        structure_overrides: Option<&[String]>,
    ) -> Self {
        let structure_context = (dimension == Dimension::OVERWORLD
            && structure_overrides.is_some_and(|overrides| !overrides.is_empty()))
        .then(|| {
            let biome_source = crate::world_info::BiomeSource::Fixed {
                biome: biome.clone(),
                biome_type: "minecraft:fixed".to_string(),
            };
            let mut context = super::VanillaGenerator::new_with_all_settings(
                seed,
                dimension.clone(),
                None,
                Some(&biome_source),
                structure_overrides,
            );
            context.flat_anchor = Some(
                crate::generation::structure::height_sampler::FlatHeightSampler::new(
                    dimension.min_y,
                    &layers,
                ),
            );
            std::sync::Arc::new(context)
        });
        Self {
            seed: seed.0,
            dimension,
            layers,
            biome,
            features,
            structure_context,
        }
    }

    pub fn step_to_biomes(&self, chunk: &mut ProtoChunk) {
        let clean_biome = self.biome.strip_prefix("minecraft:").unwrap_or(&self.biome);
        let biome_id = rocketmc_data::chunk::Biome::from_name(clean_biome)
            .map_or(rocketmc_data::chunk::Biome::PLAINS.id, |b| b.id);
        chunk.flat_biome_map.fill(biome_id);
        chunk.stage = StagedChunkEnum::Biomes;
    }

    pub fn step_to_noise(&self, chunk: &mut ProtoChunk) {
        let start_x = start_block_x(chunk.x);
        let start_z = start_block_z(chunk.z);
        for x in 0..16 {
            for z in 0..16 {
                let mut current_y = chunk.bottom_y() as i32;
                for layer in &self.layers {
                    let block = Block::from_name(&layer.block);
                    let state = block.map_or(Block::AIR.default_state, |b| b.default_state);
                    for _ in 0..layer.height {
                        if current_y < chunk.bottom_y() as i32 + chunk.height() as i32 {
                            chunk.set_block_state(start_x + x, current_y, start_z + z, state);
                            current_y += 1;
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        chunk.stage = StagedChunkEnum::Noise;
    }

    pub const fn step_to_surface(&self, chunk: &mut ProtoChunk) {
        chunk.stage = StagedChunkEnum::Surface;
    }

    pub const fn step_to_carvers(&self, chunk: &mut ProtoChunk) {
        chunk.snapshot_wg_heightmaps();
        chunk.stage = StagedChunkEnum::Carvers;
    }
}
