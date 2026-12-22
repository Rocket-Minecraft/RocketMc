use crate::generation::proto_chunk::GenerationCache;
use crate::lighting::engine::{BlockLightProvider, LightProvider};
use rocketmc_data::block_properties::{
    BlockProperties, GrassBlockLikeProperties, SnowLikeProperties,
};
use rocketmc_data::tag;
use rocketmc_data::{Block, BlockId, BlockState, BlockStateId};
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::random::RandomGenerator;

pub struct FreezeTopLayerFeature;

impl FreezeTopLayerFeature {
    pub fn generate<T: GenerationCache>(
        chunk: &mut T,
        _min_y: i8,
        _height: u16,
        _feature_name: rocketmc_data::placed_feature::PlacedFeature,
        _random: &mut RandomGenerator,
        pos: BlockPos,
    ) -> bool {
        let origin_x = pos.0.x;
        let origin_z = pos.0.z;

        for dx in 0..16i32 {
            for dz in 0..16i32 {
                let x = origin_x + dx;
                let z = origin_z + dz;

                let y = chunk.top_motion_blocking_block_height_exclusive(x, z);
                let min_y = i32::from(chunk.bottom_y());
                let max_y_exclusive = min_y + i32::from(chunk.height());
                // The top position may be one block above max_y, but the
                // support/water block sampled below it must always be in-range.
                if y <= min_y || y > max_y_exclusive {
                    continue;
                }
                let below_y = y - 1;

                let top_vec = BlockPos::new(x, y, z).0;
                let below_vec = BlockPos::new(x, below_y, z).0;
                let below = GenerationCache::get_block_state(chunk, &below_vec);
                let below_block = below.to_block_id();

                // Vanilla tests water at the water block's biome/position;
                // snow uses the biome/position at the exposed surface above it.
                // Both use altitude-adjusted temperatures rather than base values,
                // and each light check samples the block that would freeze or be snowed on.
                let sea_level = chunk.get_sea_level();
                let water_biome = chunk.get_biome_for_terrain_gen(x, below_y, z);
                let water_temp = water_biome
                    .weather
                    .compute_temperature(x as f64, below_y, z as f64, sea_level);
                if water_temp < 0.15
                    && block_light_at(chunk, x, below_y, z) < 10
                    && below_block == BlockId::WATER
                {
                    chunk.set_block_state(&below_vec, Block::ICE.default_state);
                    continue;
                }

                let biome = chunk.get_biome_for_terrain_gen(x, y, z);
                let top_temp = biome
                    .weather
                    .compute_temperature(x as f64, y, z as f64, sea_level);

                // Snow is placed at the heightmap value itself, which can be one
                // block above the dimension ceiling. Keep every candidate inside
                // the generated Y range before querying light or writing a block.
                let in_generation_bounds = y >= i32::from(chunk.bottom_y())
                    && y < i32::from(chunk.bottom_y()) + i32::from(chunk.height());
                if in_generation_bounds && biome.weather.has_precipitation() && top_temp < 0.15 {
                    let top_raw = GenerationCache::get_block_state(chunk, &top_vec);
                    // topPos must be air; belowPos must not be air (something to stand on)
                    // with a full top face (unless overridden), in darkness (vanilla
                    // only forms snow where block light is below 10).
                    if top_raw.to_state().is_air()
                        && !below.to_state().is_air()
                        && !below_block.has_tag(tag::Block::MINECRAFT_CANNOT_SUPPORT_SNOW_LAYER)
                        && (below_block.has_tag(tag::Block::MINECRAFT_SUPPORT_OVERRIDE_SNOW_LAYER)
                            || is_top_face_full(below.to_state())
                            || is_full_snow_layer(below))
                        && block_light_at(chunk, x, y, z) < 10
                    {
                        chunk.set_block_state(&top_vec, Block::SNOW.default_state);

                        // Update the `snowy` block-state property on the block below if it has one
                        if GrassBlockLikeProperties::handles_block_id(below_block) {
                            let block = below_block.to_block();
                            let mut props = GrassBlockLikeProperties::from_state_id(below);
                            props.snowy = true;
                            chunk.set_block_state(&below_vec, props.to_state_id(block).to_state());
                        }
                    }
                }
            }
        }

        true
    }
}

// `Block.isFaceFull` equivalent: the union of the collision shapes
// must fully cover the top face (per-shape checks miss multipart blocks
// whose boxes only cover it together).
fn is_top_face_full(state: &BlockState) -> bool {
    let mut boxes = Vec::new();
    let mut xs = vec![0.0, 1.0];
    let mut zs = vec![0.0, 1.0];
    for shape in state.get_block_collision_shapes() {
        if shape.max.y < 1.0 {
            continue;
        }
        let (x0, x1) = (shape.min.x.max(0.0), shape.max.x.min(1.0));
        let (z0, z1) = (shape.min.z.max(0.0), shape.max.z.min(1.0));
        if x0 < x1 && z0 < z1 {
            xs.push(x0);
            xs.push(x1);
            zs.push(z0);
            zs.push(z1);
            boxes.push((x0, x1, z0, z1));
        }
    }
    if boxes.is_empty() {
        return false;
    }
    xs.sort_by(f64::total_cmp);
    zs.sort_by(f64::total_cmp);
    xs.dedup();
    zs.dedup();
    xs.windows(2).all(|xw| {
        zs.windows(2).all(|zw| {
            boxes
                .iter()
                .any(|&(x0, x1, z0, z1)| x0 <= xw[0] && xw[1] <= x1 && z0 <= zw[0] && zw[1] <= z1)
        })
    })
}

// Vanilla's `SnowLayerBlock.canSurvive` also accepts a full eight-layer snow
// block as support, even though its collision shape is only 7/8 blocks tall.
fn is_full_snow_layer(state: BlockStateId) -> bool {
    state.to_block_id() == BlockId::SNOW && SnowLikeProperties::from_state_id(state).layers == 8
}

/// Block light at a world position during generation. Sections without
/// computed light read as 0, matching vanilla worldgen behavior.
fn block_light_at<T: GenerationCache>(chunk: &T, x: i32, y: i32, z: i32) -> u8 {
    let Some(proto) = chunk.get_chunk(x >> 4, z >> 4) else {
        return 0;
    };
    let Ok(section_idx) = usize::try_from((y - i32::from(proto.bottom_y())) / 16) else {
        return 0;
    };
    BlockLightProvider::get_light_proto(
        proto,
        section_idx,
        (x & 15) as usize,
        (y & 15) as usize,
        (z & 15) as usize,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generation::generator::{GeneratorInit, VanillaGenerator, WorldGenerator};
    use crate::generation::proto_chunk::ProtoChunk;
    use rocketmc_data::chunk::Biome;
    use rocketmc_data::dimension::Dimension;
    use rocketmc_data::placed_feature::PlacedFeature;
    use rocketmc_util::math::vector3::Vector3;
    use rocketmc_util::random::RandomGenerator;
    use rocketmc_util::random::legacy_rand::LegacyRand;
    use rocketmc_util::world_seed::Seed;

    const GROUND_Y: i32 = 63;
    const TOP_Y: i32 = GROUND_Y + 1;

    fn snowy_test_chunk() -> ProtoChunk {
        let world_gen = WorldGenerator::Noise(Box::new(VanillaGenerator::new(
            Seed(42),
            Dimension::OVERWORLD,
        )));
        let mut chunk = ProtoChunk::new(0, 0, &world_gen);
        chunk.flat_biome_map.fill(Biome::SNOWY_PLAINS.id);
        chunk
    }

    fn run_freeze(chunk: &mut ProtoChunk) {
        let mut random = RandomGenerator::Legacy(LegacyRand::from_seed(42));
        FreezeTopLayerFeature::generate(
            chunk,
            -64,
            384,
            PlacedFeature::FreezeTopLayer,
            &mut random,
            BlockPos::new(0, 0, 0),
        );
    }

    fn top_state_id(chunk: &ProtoChunk, x: i32) -> rocketmc_data::BlockStateId {
        assert_eq!(
            chunk.top_motion_blocking_block_height_exclusive(x, 0),
            TOP_Y,
            "test setup is wrong: expected ground top at Y={TOP_Y}",
        );
        GenerationCache::get_block_state(chunk, &Vector3::new(x, TOP_Y, 0))
    }

    #[test]
    fn snow_placement_rules() {
        let mut chunk = snowy_test_chunk();
        // Solid floor everywhere so every column has a sane heightmap;
        // per-case ground blocks below.
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block_state(x, GROUND_Y, z, Block::STONE.default_state);
            }
        }
        chunk.set_block_state(1, GROUND_Y, 0, Block::OAK_SLAB.default_state);
        chunk.set_block_state(2, GROUND_Y, 0, Block::SOUL_SAND.default_state);
        chunk.set_block_state(4, GROUND_Y, 0, Block::WATER.default_state);

        // Bright block light above one column only (light sections span the
        // whole chunk, so set a single nibble): snow must refuse to form there.
        let bright_section = ((TOP_Y - i32::from(chunk.bottom_y())) / 16) as usize;
        chunk.light.block_light[bright_section].set(3, (TOP_Y & 15) as usize, 0, 15);
        let bright_water_section = ((GROUND_Y - i32::from(chunk.bottom_y())) / 16) as usize;
        chunk.light.block_light[bright_water_section].set(4, (GROUND_Y & 15) as usize, 0, 15);

        run_freeze(&mut chunk);

        // Full face + dark: places.
        assert_eq!(top_state_id(&chunk, 0), Block::SNOW.default_state.id,);
        // Non-full face without override (slab): refuses.
        assert!(
            top_state_id(&chunk, 1).to_state().is_air(),
            "snow must not form on a slab",
        );
        // Non-full face with override tag (soul sand): places.
        assert_eq!(top_state_id(&chunk, 2), Block::SNOW.default_state.id,);
        // Full face but bright: refuses.
        assert!(
            top_state_id(&chunk, 3).to_state().is_air(),
            "snow must not form at block light >= 10",
        );
        assert_eq!(
            GenerationCache::get_block_state(&chunk, &Vector3::new(4, GROUND_Y, 0)),
            Block::WATER.default_state.id,
            "ice must not form at block light >= 10",
        );
    }

    fn altitude_taiga_grid() -> crate::generation::proto_chunk_test::stage_parity::TestGridCache {
        use std::collections::HashMap;

        let world_gen = WorldGenerator::Noise(Box::new(VanillaGenerator::new(
            Seed(42),
            Dimension::OVERWORLD,
        )));
        let mut chunks = HashMap::new();
        const WATER_Y: i32 = 300;

        // One ring wider than the frozen 3x3: biome blending at the outer
        // edge reads the neighbouring chunk, which must also be taiga.
        for chunk_x in -2..=2 {
            for chunk_z in -2..=2 {
                let mut chunk = ProtoChunk::new(chunk_x, chunk_z, &world_gen);
                chunk.flat_biome_map.fill(Biome::TAIGA.id);
                for local_x in 0..16 {
                    for local_z in 0..16 {
                        let x = chunk_x * 16 + local_x;
                        let z = chunk_z * 16 + local_z;
                        chunk.set_block_state(x, WATER_Y - 1, z, Block::STONE.default_state);
                        chunk.set_block_state(x, WATER_Y, z, Block::WATER.default_state);
                    }
                }
                chunks.insert((chunk_x, chunk_z), chunk);
            }
        }

        crate::generation::proto_chunk_test::stage_parity::TestGridCache {
            center_pos: (0, 0),
            chunks,
        }
    }

    fn freeze_altitude_taiga_grid(
        cache: &mut crate::generation::proto_chunk_test::stage_parity::TestGridCache,
    ) {
        for chunk_x in -1..=1 {
            for chunk_z in -1..=1 {
                let mut random = RandomGenerator::Legacy(LegacyRand::from_seed(42));
                FreezeTopLayerFeature::generate(
                    cache,
                    -64,
                    384,
                    PlacedFeature::FreezeTopLayer,
                    &mut random,
                    BlockPos::new(chunk_x * 16, 0, chunk_z * 16),
                );
            }
        }
    }

    #[test]
    fn altitude_adjusted_freezing_is_deterministic_across_chunk_borders() {
        use crate::generation::proto_chunk::GenerationCache;

        const WATER_Y: i32 = 300;
        let mut first = altitude_taiga_grid();
        let mut second = altitude_taiga_grid();
        let local_temperature =
            Biome::TAIGA
                .weather
                .compute_temperature(0.0, WATER_Y, 0.0, first.get_sea_level());
        assert!(
            Biome::TAIGA.weather.base_temperature() > 0.15,
            "test biome must have a warm base temperature",
        );
        assert!(
            local_temperature < 0.15,
            "test position must be cold enough to freeze: {local_temperature}",
        );

        freeze_altitude_taiga_grid(&mut first);
        freeze_altitude_taiga_grid(&mut second);

        // Check positions on both sides of chunk borders in the 3x3 seed-42 grid.
        for chunk_x in -1..=1 {
            for chunk_z in -1..=1 {
                for (local_x, local_z) in [(0, 0), (15, 0), (0, 15), (15, 15)] {
                    let x = chunk_x * 16 + local_x;
                    let z = chunk_z * 16 + local_z;
                    let pos = Vector3::new(x, WATER_Y, z);
                    assert_eq!(
                        GenerationCache::get_block_state(&first, &pos),
                        Block::ICE.default_state.id,
                        "altitude-cooled water did not freeze at ({x}, {WATER_Y}, {z})",
                    );
                    assert_eq!(
                        GenerationCache::get_block_state(&first, &pos),
                        GenerationCache::get_block_state(&second, &pos),
                        "seed-42 multi-chunk generation changed across repeated runs",
                    );
                }
            }
        }
    }

    #[test]
    fn top_layer_modification_does_not_write_above_world_ceiling() {
        let mut chunk = snowy_test_chunk();
        let max_y = i32::from(chunk.bottom_y()) + i32::from(chunk.height()) - 1;
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block_state(x, max_y, z, Block::STONE.default_state);
            }
        }

        run_freeze(&mut chunk);

        for x in 0..16 {
            for z in 0..16 {
                assert_eq!(
                    GenerationCache::get_block_state(&chunk, &Vector3::new(x, max_y, z),),
                    Block::STONE.default_state.id,
                    "top-layer modification must not replace blocks at the world ceiling",
                );
            }
        }
    }

    #[test]
    fn full_snow_layer_supports_snow() {
        let mut chunk = snowy_test_chunk();
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block_state(x, GROUND_Y, z, Block::STONE.default_state);
            }
        }
        // A full eight-layer snow block is only 7/8 blocks tall, so the
        // face-full check rejects it; vanilla accepts it anyway.
        let snow_8 = SnowLikeProperties { layers: 8 }.to_state_id(&Block::SNOW);
        chunk.set_block_state(4, GROUND_Y, 0, snow_8.to_state());
        chunk.flat_motion_blocking_height_map
            [ProtoChunk::local_position_to_height_map_index(4, 0)] = GROUND_Y as i16;

        run_freeze(&mut chunk);

        assert_eq!(
            top_state_id(&chunk, 4),
            Block::SNOW.default_state.id,
            "snow must form on a full eight-layer snow block",
        );
    }

    #[test]
    fn partial_snow_layer_does_not_support_snow() {
        let mut chunk = snowy_test_chunk();
        for x in 0..16 {
            for z in 0..16 {
                chunk.set_block_state(x, GROUND_Y, z, Block::STONE.default_state);
            }
        }
        let snow_4 = SnowLikeProperties { layers: 4 }.to_state_id(&Block::SNOW);
        chunk.set_block_state(4, GROUND_Y, 0, snow_4.to_state());
        chunk.flat_motion_blocking_height_map
            [ProtoChunk::local_position_to_height_map_index(4, 0)] = GROUND_Y as i16;

        run_freeze(&mut chunk);

        assert!(
            top_state_id(&chunk, 4).to_state().is_air(),
            "snow must not form on a partial snow layer",
        );
    }
}
