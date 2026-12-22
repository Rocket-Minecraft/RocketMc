use std::sync::Arc;

use rocketmc_data::{Mirror, Rotation};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::{
    math::{block_box::BlockBox, position::BlockPos, vector3::Vector3},
    random::{RandomGenerator, RandomImpl, hash_block_pos, legacy_rand::LegacyRand},
};

use crate::{
    ProtoChunk,
    generation::{
        positions::chunk_pos::{get_center_x, get_center_z, start_block_x, start_block_z},
        structure::{
            piece::StructurePieceType,
            structures::{
                StructureGenerator, StructureGeneratorContext, StructurePiece, StructurePieceBase,
                StructurePiecesCollector, StructurePosition, WorldPortalExt,
            },
            template::{BlockStateResolver, Palette, StructureTemplate, get_template},
        },
    },
};

const NUMBER_OF_BLOCKS_ALLOWED_IN_WORLD_GEN_REGION: i32 = 32;
pub const PIVOT: Vector3<i32> = Vector3::new(4, 0, 15);

const STRUCTURE_LOCATION_BEACHED: &[&str] = &[
    "shipwreck/with_mast",
    "shipwreck/sideways_full",
    "shipwreck/sideways_fronthalf",
    "shipwreck/sideways_backhalf",
    "shipwreck/rightsideup_full",
    "shipwreck/rightsideup_fronthalf",
    "shipwreck/rightsideup_backhalf",
    "shipwreck/with_mast_degraded",
    "shipwreck/rightsideup_full_degraded",
    "shipwreck/rightsideup_fronthalf_degraded",
    "shipwreck/rightsideup_backhalf_degraded",
];

const STRUCTURE_LOCATION_OCEAN: &[&str] = &[
    "shipwreck/with_mast",
    "shipwreck/upsidedown_full",
    "shipwreck/upsidedown_fronthalf",
    "shipwreck/upsidedown_backhalf",
    "shipwreck/sideways_full",
    "shipwreck/sideways_fronthalf",
    "shipwreck/sideways_backhalf",
    "shipwreck/rightsideup_full",
    "shipwreck/rightsideup_fronthalf",
    "shipwreck/rightsideup_backhalf",
    "shipwreck/with_mast_degraded",
    "shipwreck/upsidedown_full_degraded",
    "shipwreck/upsidedown_fronthalf_degraded",
    "shipwreck/upsidedown_backhalf_degraded",
    "shipwreck/sideways_full_degraded",
    "shipwreck/sideways_fronthalf_degraded",
    "shipwreck/sideways_backhalf_degraded",
    "shipwreck/rightsideup_full_degraded",
    "shipwreck/rightsideup_fronthalf_degraded",
    "shipwreck/rightsideup_backhalf_degraded",
];

const MARKERS_TO_LOOT: &[(&str, &str)] = &[
    ("map_chest", "minecraft:chests/shipwreck_map"),
    ("treasure_chest", "minecraft:chests/shipwreck_treasure"),
    ("supply_chest", "minecraft:chests/shipwreck_supply"),
];

pub struct ShipwreckGenerator {
    pub is_beached: bool,
}

impl StructureGenerator for ShipwreckGenerator {
    fn get_structure_position(
        &self,
        mut context: StructureGeneratorContext<'_>,
    ) -> Option<StructurePosition> {
        let center_x = get_center_x(context.chunk_x);
        let center_z = get_center_z(context.chunk_z);

        let center_y = if self.is_beached {
            // Vanilla `Structure.onTopOfChunkCenter`:
            // `getFirstOccupiedHeight(WORLD_SURFACE_WG)` — one below the
            // first-free surface height.
            context
                .height_sampler
                .as_deref_mut()
                .map_or(64, |s| s.estimate_height(center_x, center_z) - 1)
        } else {
            context
                .height_sampler
                .as_deref_mut()
                .map_or(context.sea_level, |s| {
                    s.estimate_ocean_floor_height(center_x, center_z)
                })
        };

        let rotation_idx = context.random.next_bounded_i32(4) as u8;
        let rotation = Rotation::from_index(rotation_idx);

        let start_x = start_block_x(context.chunk_x);
        let start_z = start_block_z(context.chunk_z);
        let position = Vector3::new(start_x, 90, start_z);

        let pool = if self.is_beached {
            STRUCTURE_LOCATION_BEACHED
        } else {
            STRUCTURE_LOCATION_OCEAN
        };
        let template_idx = context.random.next_bounded_i32(pool.len() as i32) as usize;
        let template_name = pool[template_idx];
        let template = get_template(template_name)?;

        let mut piece = ShipwreckPiece::new(template, position, rotation);

        // Vanilla `ShipwreckPiece.postProcess` anchors the wreck on the
        // heightmap over the template's FULL footprint: every column from
        // the template position to the corner `+ (size.x - 1, 0, size.z - 1)`,
        // `OCEAN_FLOOR_WG` for ocean wrecks (mean of all columns) and
        // `WORLD_SURFACE_WG` for beached ones (minimum, then
        // `calculateBeachedPosition`). A four-corner sample drifts the anchor
        // on sloped terrain and buried or floated the wreck.
        //
        // Per-chunk heightmaps must NOT be used here: the template spans
        // several chunks and a chunk's heightmap reads wrap out-of-chunk
        // coordinates, which placed shipwrecks at terrain heights of
        // whichever chunk generated first.
        let template_size = piece.template.size;
        let template_origin = piece.template_position;
        let columns = template_size.x.saturating_mul(template_size.z).max(0);
        let height = if columns == 0 {
            // Vanilla `baseSize == 0`: a single height sample at the
            // template position.
            context
                .height_sampler
                .as_deref_mut()
                .map_or(context.sea_level, |sampler| {
                    if self.is_beached {
                        sampler.estimate_height(template_origin.x, template_origin.z)
                    } else {
                        sampler.estimate_ocean_floor_height(template_origin.x, template_origin.z)
                            + 1
                    }
                })
        } else if let Some(sampler) = context.height_sampler.as_deref_mut() {
            let mut min_y = i32::MAX;
            let mut mean = 0;
            for x in template_origin.x..template_origin.x + template_size.x {
                for z in template_origin.z..template_origin.z + template_size.z {
                    let column_height = if self.is_beached {
                        sampler.estimate_height(x, z)
                    } else {
                        // Vanilla `ShipwreckPiece.postProcess` anchors on
                        // `level.getHeight(OCEAN_FLOOR_WG, x, z)` — the
                        // *first-free* height, one above the highest occupied
                        // block. Without the +1 every ocean wreck sat one
                        // block too deep, burying the hull bottom row.
                        sampler.estimate_ocean_floor_height(x, z) + 1
                    };
                    mean += column_height;
                    min_y = min_y.min(column_height);
                }
            }
            if self.is_beached {
                piece.calculate_beached_position(min_y, &mut context.random)
            } else {
                mean / columns
            }
        } else {
            context.sea_level
        };

        // Vanilla keeps the start at y = 90 until `postProcess`, so only
        // remember the anchor here and move the piece when it is placed.
        piece.anchor_height = Some(height);

        let mut collector = StructurePiecesCollector::default();
        collector.add_piece(Box::new(piece));

        Some(StructurePosition {
            start_pos: BlockPos::new(center_x, center_y, center_z),
            collector: Arc::new(collector.into()),
        })
    }
}

pub struct ShipwreckPiece {
    piece: StructurePiece,
    template: Arc<StructureTemplate>,
    rotation: Rotation,
    template_position: Vector3<i32>,
    anchor_height: Option<i32>,
}

impl ShipwreckPiece {
    #[must_use]
    pub fn new(
        template: Arc<StructureTemplate>,
        position: Vector3<i32>,
        rotation: Rotation,
    ) -> Self {
        let bounding_box = StructureTemplate::get_bounding_box_static(
            position,
            rotation,
            PIVOT,
            Mirror::None,
            template.size,
        );

        Self {
            piece: StructurePiece::new(StructurePieceType::Shipwreck, bounding_box, 0),
            template,
            rotation,
            template_position: position,
            anchor_height: None,
        }
    }

    /// Vanilla `StructurePlaceSettings.getRandomPalette`: the wood variant is
    /// picked by a `Mth.getSeed(templatePosition)`-seeded `RandomSource.create`
    /// (`nextInt(palettes.len())`), i.e. a `LegacyRandomSource` — and the
    /// template position is the **final, height-adjusted** one (vanilla's
    /// postProcess passes the adjusted position), so the pick is made per
    /// placement call against the current anchor.
    #[must_use]
    fn palette_index(&self) -> usize {
        let palette_count = self.template.palettes.len();
        if palette_count == 0 {
            return 0;
        }
        let seed = hash_block_pos(
            self.template_position.x,
            self.template_position.y,
            self.template_position.z,
        );
        let mut rng = LegacyRand::from_seed(seed as u64);
        rng.next_bounded_i32(palette_count as i32) as usize
    }

    /// Vanilla `ShipwreckPiece.isTooBigToFitInWorldGenRegion`: only the X and
    /// Y sizes are checked against the world-gen region bound.
    #[must_use]
    pub fn is_too_big_to_fit_in_world_gen_region(&self) -> bool {
        self.template.size.x > NUMBER_OF_BLOCKS_ALLOWED_IN_WORLD_GEN_REGION
            || self.template.size.y > NUMBER_OF_BLOCKS_ALLOWED_IN_WORLD_GEN_REGION
    }

    #[must_use]
    pub fn calculate_beached_position(&self, min_y: i32, random: &mut RandomGenerator) -> i32 {
        min_y - self.template.size.y / 2 - random.next_bounded_i32(3)
    }

    pub fn adjust_position_height(&mut self, new_height: i32) {
        self.template_position.y = new_height;
        self.piece.bounding_box = StructureTemplate::get_bounding_box_static(
            self.template_position,
            self.rotation,
            PIVOT,
            Mirror::None,
            self.template.size,
        );
    }

    fn handle_data_marker(
        marker_id: &str,
        position: Vector3<i32>,
        chunk: &mut ProtoChunk,
        chunk_box: &BlockBox,
        random: &mut RandomGenerator,
    ) {
        let Some((_, loot_table)) = MARKERS_TO_LOOT.iter().find(|(k, _)| *k == marker_id) else {
            return;
        };

        let chest_pos = Vector3::new(position.x, position.y - 1, position.z);
        if !chunk_box.contains_pos(&chest_pos) {
            return;
        }

        // Vanilla `RandomizableContainer.setBlockEntityLootTable(level,
        // random, pos.below(), lootTable)`: the loot table is stamped onto a
        // chest **block entity that already exists** (the template's chest
        // NBT, placed by the block loop in this same pass — the marker sits
        // directly above its chest, so both are always in the same chunk);
        // without a block entity it is a no-op. The seed is
        // `random.nextLong()` from the placement random — sequential draws
        // shared by all chests of the wreck, not a per-position hash.
        let seed = random.next_i64();
        if let Some(existing) = chunk.pending_block_entities.iter_mut().find(|nbt| {
            nbt.get_int("x") == Some(chest_pos.x)
                && nbt.get_int("y") == Some(chest_pos.y)
                && nbt.get_int("z") == Some(chest_pos.z)
        }) {
            existing.put_string("LootTable", (*loot_table).to_string());
            existing.put_long("LootTableSeed", seed);
        }
    }
}

impl StructurePieceBase for ShipwreckPiece {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn get_structure_piece(&self) -> &StructurePiece {
        &self.piece
    }

    fn get_structure_piece_mut(&mut self) -> &mut StructurePiece {
        &mut self.piece
    }

    #[expect(clippy::too_many_lines)]
    fn place(
        &mut self,
        chunk: &mut ProtoChunk,
        _block_registry: &dyn WorldPortalExt,
        random: &mut RandomGenerator,
        _seed: i64,
        chunk_box: &BlockBox,
    ) {
        if let Some(height) = self.anchor_height.take() {
            self.adjust_position_height(height);
        }

        // The placement height was fixed once, from noise-sampled terrain
        // heights over the whole footprint, when the structure position was
        // computed (`ShipwreckGenerator::get_structure_position`). Nothing
        // here may re-derive it from this chunk's heightmaps: the hull spans
        // several chunks and heightmap reads wrap out-of-chunk coordinates.

        // The palette variant (26.3 wood types) is picked per placement from
        // the final adjusted template position (vanilla's postProcess passes
        // the adjusted position to `getRandomPalette`), so every chunk of
        // this shipwreck places the same wood.
        let palette_index = self.palette_index();
        let palette = self
            .template
            .palettes
            .get(palette_index)
            .map(Palette::blocks)
            .unwrap_or(&[]);

        // Place non-marker blocks
        let box_limit = self.piece.bounding_box;
        for block in palette {
            let palette_entry = &block.state;

            if palette_entry.name == "minecraft:structure_block"
                || palette_entry.name == "minecraft:air"
                || palette_entry.name == "minecraft:structure_void"
                || palette_entry.name == "structure_void"
            {
                continue;
            }

            let rel_pos = StructureTemplate::transform_block_pos(
                block.pos,
                Mirror::None,
                self.rotation,
                PIVOT,
            );
            let world_pos = self.template_position + rel_pos;

            if !box_limit.contains_pos(&world_pos) || !chunk_box.contains_pos(&world_pos) {
                continue;
            }

            let Some(mut state) =
                BlockStateResolver::resolve(palette_entry, self.rotation, Mirror::None)
            else {
                continue;
            };

            if chunk.get_block_state(&world_pos).to_block_id() == rocketmc_data::Block::WATER.id {
                let mut modified_entry = palette_entry.clone();
                if let Some(waterlogged) =
                    modified_entry.properties.iter_mut().find_map(|p| match p {
                        rocketmc_data::Property::Waterlogged(w) => Some(w),
                        _ => None,
                    })
                {
                    *waterlogged = true;
                    if let Some(waterlogged_state) =
                        BlockStateResolver::resolve(&modified_entry, self.rotation, Mirror::None)
                    {
                        state = waterlogged_state;
                    }
                }
            }

            chunk.set_block_state(world_pos.x, world_pos.y, world_pos.z, state);

            let final_block = rocketmc_data::Block::from_id(state.id.to_block_id());
            let block_entity_id =
                crate::generation::structure::template::get_block_entity_id(final_block.name);
            if block.nbt.is_some() || block_entity_id.is_some() {
                let fallback_id = block_entity_id.unwrap_or(final_block.name);
                let mut placed_nbt = NbtCompound::new();

                placed_nbt.put_string("id", fallback_id.to_string());
                placed_nbt.put_int("x", world_pos.x);
                placed_nbt.put_int("y", world_pos.y);
                placed_nbt.put_int("z", world_pos.z);

                if let Some(template_nbt) = &block.nbt {
                    for (key, value) in &template_nbt.child_tags {
                        if key.as_ref() != "x"
                            && key.as_ref() != "y"
                            && key.as_ref() != "z"
                            && key.as_ref() != "id"
                        {
                            placed_nbt.child_tags.insert(key.clone(), value.clone());
                        }
                    }
                }

                if placed_nbt.get_string("LootTable").is_some()
                    && placed_nbt.get_long("LootTableSeed").is_none()
                {
                    let mut rng =
                        LegacyRand::from_seed(
                            hash_block_pos(world_pos.x, world_pos.y, world_pos.z) as u64,
                        );
                    placed_nbt.put_long("LootTableSeed", rng.next_i64());
                }

                chunk.add_block_entity(placed_nbt);
            }
        }

        // Process data markers
        for block in palette {
            let palette_entry = &block.state;
            if palette_entry.name == "minecraft:structure_block"
                && let Some(nbt) = &block.nbt
            {
                let mode = nbt.get_string("mode").unwrap_or("");
                if mode == "DATA" {
                    let metadata = nbt.get_string("metadata").unwrap_or("");
                    let rel_pos = StructureTemplate::transform_block_pos(
                        block.pos,
                        Mirror::None,
                        self.rotation,
                        PIVOT,
                    );
                    let world_pos = self.template_position + rel_pos;
                    Self::handle_data_marker(metadata, world_pos, chunk, chunk_box, random);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generation::get_world_gen;
    use crate::world::{BlockAccessor, WorldPortalExt};
    use rocketmc_data::dimension::Dimension;
    use rocketmc_util::world_seed::Seed;

    struct DummyPortalExt;
    impl WorldPortalExt for DummyPortalExt {
        fn can_place_at(
            &self,
            _block: &rocketmc_data::Block,
            _state: &rocketmc_data::BlockState,
            _block_accessor: &dyn BlockAccessor,
            _block_pos: &BlockPos,
        ) -> bool {
            true
        }

        fn mirror(
            &self,
            _block: &rocketmc_data::Block,
            state_id: rocketmc_data::BlockStateId,
            mirror: rocketmc_data::Mirror,
        ) -> &'static rocketmc_data::BlockState {
            rocketmc_data::BlockState::from_id(state_id).mirror(mirror)
        }

        fn rotate(
            &self,
            _block: &rocketmc_data::Block,
            state_id: rocketmc_data::BlockStateId,
            rotation: rocketmc_data::Rotation,
        ) -> &'static rocketmc_data::BlockState {
            rocketmc_data::BlockState::from_id(state_id).rotate(rotation)
        }

        fn spawn_mobs_for_chunk_generation(
            &self,
            _cache: &mut dyn crate::generation::proto_chunk::GenerationCache,
            _biome: &'static rocketmc_data::biome::Biome,
            _chunk_x: i32,
            _chunk_z: i32,
        ) {
        }
    }

    /// Vanilla `rightsideup_full` (26.3): 662 palette entries, 3 of which are
    /// DATA structure blocks (skipped like `BlockIgnoreProcessor.STRUCTURE_AND_AIR`),
    /// so 659 blocks must land in the world and 3 loot chests must exist with
    /// the shipwreck map/treasure/supply loot tables.
    #[test]
    fn rightsideup_full_places_all_blocks_and_three_loot_chests() {
        let world_gen = get_world_gen(
            Seed(0),
            Dimension::OVERWORLD,
            false,
            Vec::new(),
            String::new(),
        );
        let template = get_template("shipwreck/rightsideup_full").expect("template missing");

        // Template is 9x9x28 at origin (0, 64, 0); it spans chunks (0, 0) and
        // (0, 1) along +Z.
        let position = Vector3::new(0, 64, 0);
        let mut piece = ShipwreckPiece::new(template, position, Rotation::None);
        piece.adjust_position_height(64);

        let mut placed_blocks = 0usize;
        let mut chest_entities: Vec<(i32, i32, i32, String)> = Vec::new();

        for chunk_z in 0..2 {
            let mut chunk = crate::ProtoChunk::new(0, chunk_z, &world_gen);
            let chunk_box = BlockBox::new(
                0,
                chunk.bottom_y() as i32,
                chunk_z * 16,
                15,
                chunk.bottom_y() as i32 + chunk.height() as i32 - 1,
                chunk_z * 16 + 15,
            );
            let mut random = RandomGenerator::Legacy(LegacyRand::from_seed(1234));
            piece.place(&mut chunk, &DummyPortalExt, &mut random, 0, &chunk_box);

            for x in 0..16 {
                for y in 0..(chunk.height() as i32) {
                    for z in 0..16 {
                        let pos = Vector3::new(x, chunk.bottom_y() as i32 + y, chunk_z * 16 + z);
                        if !chunk.is_air(&pos) {
                            placed_blocks += 1;
                        }
                    }
                }
            }

            for nbt in chunk.pending_block_entities.iter() {
                if nbt.get_string("id") == Some("minecraft:chest") {
                    let x = nbt.get_int("x").unwrap_or_default();
                    let y = nbt.get_int("y").unwrap_or_default();
                    let z = nbt.get_int("z").unwrap_or_default();
                    let loot = nbt.get_string("LootTable").unwrap_or_default().to_string();
                    chest_entities.push((x, y, z, loot));
                }
            }
        }

        // 662 template entries - 3 DATA structure blocks = 659 blocks.
        assert_eq!(
            placed_blocks, 659,
            "shipwreck hull must place without holes"
        );

        chest_entities.sort();
        assert_eq!(
            chest_entities,
            vec![
                (4, 66, 8, "minecraft:chests/shipwreck_supply".to_string()),
                (5, 66, 18, "minecraft:chests/shipwreck_map".to_string()),
                (6, 68, 24, "minecraft:chests/shipwreck_treasure".to_string()),
            ],
            "all three shipwreck loot chests must be wired to their loot tables"
        );
    }
}
