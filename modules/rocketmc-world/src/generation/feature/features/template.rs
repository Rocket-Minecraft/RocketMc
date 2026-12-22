use std::sync::Arc;

use rocketmc_data::{BlockState, BlockStateId, Rotation};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::{
    HeightMap,
    math::{block_box::BlockBox, pool::Weighted, position::BlockPos, vector3::Vector3},
    random::{RandomGenerator, RandomImpl},
};

use crate::generation::{
    proto_chunk::GenerationCache,
    structure::template::{
        BlockPlacer, StructureProcessor, StructureTemplate, global_cache, load_processor_list,
        place_template, processor::HeightmapType,
    },
};

/// Rotations used when a template entry does not list any.
const ALL_ROTATIONS: [Rotation; 4] = Rotation::values();

/// One entry of the `templates` weighted list.
pub struct TemplateEntry {
    /// Fully qualified structure template id, for example `minecraft:desert_well/well`.
    pub id: &'static str,
    /// Rotations to pick from; `None` means all four.
    pub rotations: Option<&'static [Rotation]>,
}

/// Places an NBT structure template picked from a weighted list.
pub struct TemplateFeature {
    pub templates: Vec<Weighted<TemplateEntry>>,
    /// Processor list id resolved through `load_processor_list`; inline lists get a generated id.
    pub processors: Option<&'static str>,
}

impl TemplateFeature {
    /// Picks a template and then one of its rotations (never a mirror) and places it centered
    /// on `origin`. Returns whether a template was placed.
    pub fn generate<T: GenerationCache>(
        &self,
        chunk: &mut T,
        min_y: i8,
        height: u16,
        random: &mut RandomGenerator,
        origin: BlockPos,
    ) -> bool {
        let Some(entry) = self.pick_template(random) else {
            return false;
        };
        let rotations: &[Rotation] = entry.rotations.unwrap_or(&ALL_ROTATIONS);
        if rotations.is_empty() {
            return false;
        }
        let rotation =
            usize::try_from(random.next_bounded_i32(i32::try_from(rotations.len()).unwrap_or(1)))
                .ok()
                .and_then(|index| rotations.get(index).copied())
                .unwrap_or_default();

        let Some(template) = global_cache().get(entry.id) else {
            tracing::warn!(
                "Unknown structure template '{}' in template feature",
                entry.id
            );
            return false;
        };
        let processors = self.processors.map_or_else(
            || Arc::<[StructureProcessor]>::from([]),
            load_processor_list,
        );

        Self::place(
            chunk,
            &template,
            &processors,
            rotation,
            min_y,
            height,
            origin,
        )
    }

    fn pick_template(&self, random: &mut RandomGenerator) -> Option<&TemplateEntry> {
        let total_weight: i32 = self.templates.iter().map(|entry| entry.weight.max(0)).sum();
        if total_weight <= 0 {
            return None;
        }
        let mut roll = random.next_bounded_i32(total_weight);
        for entry in &self.templates {
            roll -= entry.weight.max(0);
            if roll < 0 {
                return Some(&entry.data);
            }
        }
        None
    }

    /// Places `template` rotated by `rotation` and centered on `origin` in X/Z (the rotated
    /// footprint is centered, so rotating never swings the template around a corner).
    ///
    /// Blocks outside `min_y..min_y + height` are skipped. Returns `false` without placing when the
    /// template's vertical extent does not overlap that range at all.
    pub fn place<T: GenerationCache>(
        chunk: &mut T,
        template: &StructureTemplate,
        processors: &[StructureProcessor],
        rotation: Rotation,
        min_y: i8,
        height: u16,
        origin: BlockPos,
    ) -> bool {
        let lowest_y = i32::from(min_y);
        let highest_y = lowest_y + i32::from(height) - 1;
        if origin.0.y > highest_y || origin.0.y + template.size.y - 1 < lowest_y {
            return false;
        }

        let rotated_size = rotation.transform_size(template.size);
        let corner = Vector3::new(
            origin.0.x - rotated_size.x / 2,
            origin.0.y,
            origin.0.z - rotated_size.z / 2,
        );
        let y_bounds = BlockBox {
            min: Vector3::new(i32::MIN, lowest_y, i32::MIN),
            max: Vector3::new(i32::MAX, highest_y, i32::MAX),
        };
        place_template(
            &mut CachePlacer(chunk),
            template,
            corner,
            (0, 0),
            rotation,
            false,
            false,
            processors,
            Some(&y_bounds),
        );
        true
    }
}

/// Lets the shared template placement write into a generation cache.
struct CachePlacer<'a, T: GenerationCache>(&'a mut T);

impl<T: GenerationCache> BlockPlacer for CachePlacer<'_, T> {
    fn get_block_state(&self, pos: &Vector3<i32>) -> BlockStateId {
        GenerationCache::get_block_state(&*self.0, pos)
    }

    fn set_block_state(&mut self, pos: &Vector3<i32>, state: &BlockState) {
        GenerationCache::set_block_state(&mut *self.0, pos, state);
    }

    fn add_block_entity(&mut self, nbt: NbtCompound) {
        if let (Some(x), Some(y), Some(z)) = (nbt.get_int("x"), nbt.get_int("y"), nbt.get_int("z"))
        {
            GenerationCache::add_block_entity(&mut *self.0, &Vector3::new(x, y, z), nbt);
        }
    }

    fn gravity_height(&self, heightmap: HeightmapType, x: i32, z: i32) -> Option<i32> {
        let heightmap = match heightmap {
            HeightmapType::WorldSurfaceWg => HeightMap::WorldSurfaceWg,
            HeightmapType::WorldSurface => HeightMap::WorldSurface,
            HeightmapType::OceanFloorWg => HeightMap::OceanFloorWg,
            HeightmapType::OceanFloor => HeightMap::OceanFloor,
            HeightmapType::MotionBlocking => HeightMap::MotionBlocking,
            HeightmapType::MotionBlockingNoLeaves => HeightMap::MotionBlockingNoLeaves,
        };
        Some(GenerationCache::get_top_y(&*self.0, &heightmap, x, z))
    }
}

#[cfg(test)]
mod tests {
    use rocketmc_data::{Block, Rotation, dimension::Dimension};
    use rocketmc_util::{
        math::{pool::Weighted, position::BlockPos, vector3::Vector3},
        random::{RandomGenerator, RandomImpl, legacy_rand::LegacyRand},
        world_seed::Seed,
    };

    use super::{TemplateEntry, TemplateFeature};
    use crate::generation::{
        generator::{GeneratorInit, VanillaGenerator, WorldGenerator},
        proto_chunk::{GenerationCache, ProtoChunk},
        structure::template::get_template,
    };

    const SPRING: &str = "minecraft:spring/sulfur_spring_small_1";
    const WELL: &str = "minecraft:desert_well/well";
    const MIN_Y: i8 = -64;
    const HEIGHT: u16 = 384;

    fn test_chunk() -> ProtoChunk {
        let world_gen = WorldGenerator::Noise(Box::new(VanillaGenerator::new(
            Seed(42),
            Dimension::OVERWORLD,
        )));
        ProtoChunk::new(0, 0, &world_gen)
    }

    fn is_block(chunk: &ProtoChunk, x: i32, y: i32, z: i32, block: &Block) -> bool {
        GenerationCache::get_block_state(chunk, &Vector3::new(x, y, z)).to_block_id() == block.id
    }

    /// Places the spring template centered on (8, y, 8). Its single `magma_block` sits at local
    /// (3, 5, 4) of an 8x11x9 template; the centered corner is `8 - rotated_size / 2` per axis.
    fn place_spring(rotation: Rotation, origin_y: i32) -> (ProtoChunk, bool) {
        let mut chunk = test_chunk();
        let template = get_template(SPRING);
        assert!(template.is_some());
        let placed = template.is_some_and(|template| {
            TemplateFeature::place(
                &mut chunk,
                &template,
                &[],
                rotation,
                MIN_Y,
                HEIGHT,
                BlockPos::new(8, origin_y, 8),
            )
        });
        (chunk, placed)
    }

    #[test]
    fn rotation_is_centered_on_the_origin() {
        // Corner is (8 - 4, 8 - 4) for 8x9 footprints (None, 180) and (8 - 4, 8 - 4) for the
        // swapped 9x8 ones; the marker's rotated local x/z are (3,4), (4,3), (4,4) and (4,4).
        let cases = [
            (Rotation::None, (3, 4)),
            (Rotation::Clockwise90, (4, 3)),
            (Rotation::Rotate180, (4, 4)),
            (Rotation::CounterClockwise90, (4, 4)),
        ];
        for (rotation, (local_x, local_z)) in cases {
            let (chunk, placed) = place_spring(rotation, 60);
            assert!(placed);
            assert!(
                is_block(
                    &chunk,
                    4 + local_x,
                    60 + 5,
                    4 + local_z,
                    &Block::MAGMA_BLOCK
                ),
                "{rotation:?}"
            );
        }
    }

    #[test]
    fn blocks_outside_the_generation_height_are_skipped() {
        // Spans y -67..=-57: the lowest three layers are below the world, the marker is not.
        let (chunk, placed) = place_spring(Rotation::None, -67);
        assert!(placed);
        assert!(is_block(&chunk, 4 + 3, -67 + 5, 4 + 4, &Block::MAGMA_BLOCK));

        // Entirely above or below the world: nothing is placed.
        let (_, placed) = place_spring(Rotation::None, i32::from(MIN_Y) - 20);
        assert!(!placed);
        let (_, placed) = place_spring(Rotation::None, i32::from(HEIGHT) + 10);
        assert!(!placed);
    }

    #[test]
    fn explicit_rotation_list_is_the_only_source_of_rotation() {
        static ONLY_CLOCKWISE: [Rotation; 1] = [Rotation::Clockwise90];
        let feature = TemplateFeature {
            templates: vec![Weighted {
                data: TemplateEntry {
                    id: SPRING,
                    rotations: Some(&ONLY_CLOCKWISE),
                },
                weight: 1,
            }],
            processors: None,
        };
        let mut chunk = test_chunk();
        let mut random = RandomGenerator::Legacy(LegacyRand::from_seed(42));

        assert!(feature.generate(
            &mut chunk,
            MIN_Y,
            HEIGHT,
            &mut random,
            BlockPos::new(8, 60, 8)
        ));
        // Same position as the explicit Clockwise90 case above.
        assert!(is_block(&chunk, 4 + 4, 60 + 5, 4 + 3, &Block::MAGMA_BLOCK));
    }

    #[test]
    fn generate_draws_exactly_one_value_for_the_template_and_one_for_rotation() {
        let feature = TemplateFeature {
            templates: vec![Weighted {
                data: TemplateEntry {
                    id: WELL,
                    rotations: None,
                },
                weight: 1,
            }],
            processors: None,
        };
        let mut chunk = test_chunk();
        let mut used = RandomGenerator::Legacy(LegacyRand::from_seed(42));
        let mut expected = RandomGenerator::Legacy(LegacyRand::from_seed(42));

        assert!(feature.generate(
            &mut chunk,
            MIN_Y,
            HEIGHT,
            &mut used,
            BlockPos::new(8, 70, 8)
        ));
        // One draw to pick the template (total weight 1) and one for the rotation; no mirror draw.
        expected.next_bounded_i32(1);
        expected.next_bounded_i32(4);
        assert_eq!(used.next_i32(), expected.next_i32());
    }

    #[test]
    fn seeded_generate_places_the_whole_well_whatever_the_orientation() {
        let mut chunk = test_chunk();
        let mut random = RandomGenerator::Legacy(LegacyRand::from_seed(42));
        let feature = TemplateFeature {
            templates: vec![Weighted {
                data: TemplateEntry {
                    id: WELL,
                    rotations: None,
                },
                weight: 1,
            }],
            processors: None,
        };

        let origin = BlockPos::new(7, 70, 7);

        let placed = feature.generate(&mut chunk, MIN_Y, HEIGHT, &mut random, origin);

        assert!(placed);
        // The 5x7x5 well has 90 sandstone blocks, 12 slabs and 5 water blocks in any orientation.
        let (mut sandstone, mut slabs, mut water) = (0, 0, 0);
        for x in 5..10 {
            for y in 70..77 {
                for z in 5..10 {
                    sandstone += i32::from(is_block(&chunk, x, y, z, &Block::SANDSTONE));
                    slabs += i32::from(is_block(&chunk, x, y, z, &Block::SANDSTONE_SLAB));
                    water += i32::from(is_block(&chunk, x, y, z, &Block::WATER));
                }
            }
        }
        assert_eq!((sandstone, slabs, water), (90, 12, 5));
    }

    #[test]
    fn empty_template_list_places_nothing() {
        let mut chunk = test_chunk();
        let mut random = RandomGenerator::Legacy(LegacyRand::from_seed(42));
        let feature = TemplateFeature {
            templates: Vec::new(),
            processors: None,
        };
        let origin = BlockPos::new(7, 70, 7);
        assert!(!feature.generate(&mut chunk, MIN_Y, HEIGHT, &mut random, origin));
    }
}
