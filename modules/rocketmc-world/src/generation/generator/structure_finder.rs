use rocketmc_data::structures::{
    BoundingBoxType, ConcentricRingsStructurePlacement, RandomSpreadStructurePlacement, SpawnEntry,
    SpawnOverride, Structure, StructureKeys, StructurePlacement, StructurePlacementType,
    StructureSet,
};
use rocketmc_util::math::{floor_div, position::BlockPos};
use std::sync::OnceLock;

use crate::generation::noise::router::multi_noise_sampler::MultiNoiseSampler;
use crate::generation::structure::placement::{
    GlobalStructureCache, StrongholdLayout, get_structure_chunk_in_region,
    should_generate_structure,
};

use super::WorldGenerator;

/// Vanilla `StructurePlacement.locateOffset`, applied by `getLocatePos`
/// (`chunk min block + locateOffset`). In the vanilla registry only the
/// `minecraft:buried_treasures` set defines one, `[9, 0, 9]`, which is where
/// the chest piece is placed (`(chunk << 4) + 9`). Without it, buried
/// treasure maps and `/locate` pointed up to 9 blocks away from the chest.
const BURIED_TREASURE_LOCATE_OFFSET: i32 = 9;

fn locate_offset_for_set(structure_set: &StructureSet) -> i32 {
    if structure_set
        .structures
        .iter()
        .any(|entry| entry.structure == StructureKeys::BuriedTreasure)
    {
        BURIED_TREASURE_LOCATE_OFFSET
    } else {
        0
    }
}

/// Placement-only variant for callers that do not know the structure set:
/// the buried-treasure placement is the only one with `spacing = 1` and
/// `separation = 0`.
const fn locate_offset_for_placement(placement: &RandomSpreadStructurePlacement) -> i32 {
    if placement.spacing == 1 && placement.separation == 0 {
        BURIED_TREASURE_LOCATE_OFFSET
    } else {
        0
    }
}

/// Block-level position of a found structure plus squared distance from the
/// search origin, used internally to track the running nearest candidate.
#[derive(Debug, Clone)]
pub struct FoundStructure {
    pub pos: BlockPos,
    pub distance_sq: f64,
}

/// Finds the block position of the nearest structure whose placement is listed
/// in `placements`, within `max_search_radius` chunk-region rings.
///
/// Mirrors the two-pass logic in vanilla's
/// `ChunkGenerator.findNearestMapStructure`:
///
/// 1. **Concentric-rings** placements (strongholds) are resolved in one pass
///    from the pre-computed [`GlobalStructureCache`].
/// 2. **Random-spread** placements are searched ring-by-ring outward, stopping
///    at the first radius that produces any result.
///
/// The best candidate from both passes is returned.
///
/// Returns [`StructureSearch::Pending`] while the stronghold positions are still
/// being computed, so the caller can retry instead of reporting a wrong result.
pub fn find_nearest_structure(
    origin: BlockPos,
    placements: &[&StructurePlacement],
    max_search_radius: i32,
    world_seed: i64,
    global_cache: &GlobalStructureCache,
) -> StructureSearch {
    if placements.is_empty() {
        return StructureSearch::NotFound;
    }

    let mut nearest: Option<FoundStructure> = None;

    // ── Pass 1: Concentric-rings (strongholds) ──────────────────────────────
    for p in placements {
        if let StructurePlacementType::ConcentricRings(rings) = &p.placement_type {
            match find_nearest_concentric(origin, rings, global_cache) {
                ConcentricSearch::Pending => return StructureSearch::Pending,
                ConcentricSearch::Done(Some(found))
                    if nearest
                        .as_ref()
                        .is_none_or(|n| found.distance_sq < n.distance_sq) =>
                {
                    nearest = Some(found);
                }
                ConcentricSearch::Done(_) => {}
            }
        }
    }

    let random_spread: Vec<(&RandomSpreadStructurePlacement, u32)> = placements
        .iter()
        .filter_map(|p| {
            if let StructurePlacementType::RandomSpread(r) = &p.placement_type {
                Some((r, p.salt))
            } else {
                None
            }
        })
        .collect();

    if !random_spread.is_empty() {
        let chunk_origin_x = origin.0.x >> 4;
        let chunk_origin_z = origin.0.z >> 4;

        'radius: for radius in 0..=max_search_radius {
            for (placement, salt) in &random_spread {
                if let Some(found) = find_nearest_random_spread_at_radius(
                    origin,
                    chunk_origin_x,
                    chunk_origin_z,
                    radius,
                    world_seed,
                    placement,
                    *salt,
                ) {
                    if nearest
                        .as_ref()
                        .is_none_or(|n| found.distance_sq < n.distance_sq)
                    {
                        nearest = Some(found);
                    }
                    break 'radius;
                }
            }
        }
    }

    nearest.map_or(StructureSearch::NotFound, |f| StructureSearch::Found(f.pos))
}

/// Result of [`find_nearest_structure`].
#[derive(Debug, Clone)]
pub enum StructureSearch {
    Found(BlockPos),
    NotFound,
    Pending,
}

/// Finds the nearest candidate that actually produces one of `target_structures`.
///
/// Returns the position along with which of the targets was found. Explorer maps
/// and `/locate structure` use this instead of pointing at a placement-only
/// candidate whose biome may reject the requested structure.
#[must_use]
pub fn find_nearest_structure_start(
    origin: BlockPos,
    structure_set: &StructureSet,
    target_structures: &[rocketmc_data::structures::StructureKeys],
    max_search_radius: i32,
    generator: &WorldGenerator,
) -> Option<(BlockPos, rocketmc_data::structures::StructureKeys)> {
    search_structure_starts(
        origin,
        &[(structure_set, target_structures)],
        max_search_radius,
        generator,
        false,
    )
}

/// Searches every placement at each radius before advancing to the next ring.
#[must_use]
pub fn find_nearest_structure_start_in_sets(
    origin: BlockPos,
    searches: &[(&StructureSet, &[rocketmc_data::structures::StructureKeys])],
    max_search_radius: i32,
    generator: &WorldGenerator,
) -> Option<(BlockPos, rocketmc_data::structures::StructureKeys)> {
    search_structure_starts(origin, searches, max_search_radius, generator, true)
}

#[expect(clippy::too_many_lines)]
fn search_structure_starts(
    origin: BlockPos,
    searches: &[(&StructureSet, &[rocketmc_data::structures::StructureKeys])],
    max_search_radius: i32,
    generator: &WorldGenerator,
    first_in_each_placement: bool,
) -> Option<(BlockPos, rocketmc_data::structures::StructureKeys)> {
    use crate::{
        biome::{BiomeSupplier, MultiNoiseBiomeSupplier},
        generation::{
            noise::router::multi_noise_sampler::MultiNoiseSampler,
            structure::{
                height_sampler::NoiseHeightSampler,
                lazily_generate_structure,
                placement::should_generate_structure,
                structures::{StructureGeneratorContext, create_chunk_random},
            },
        },
    };
    use rocketmc_data::structures::Structure;

    let WorldGenerator::Noise(noise_generator) = generator else {
        return None;
    };
    let chunk_origin_x = origin.0.x >> 4;
    let chunk_origin_z = origin.0.z >> 4;
    let world_seed = noise_generator.random_config.seed as i64;
    let global_cache = &noise_generator.global_structure_cache;

    for radius in 0..=max_search_radius {
        let mut nearest: Option<(FoundStructure, rocketmc_data::structures::StructureKeys)> = None;
        'placement: for &(structure_set, target_structures) in searches {
            let StructurePlacementType::RandomSpread(placement) =
                &structure_set.placement.placement_type
            else {
                continue;
            };
            let region_origin_x = floor_div(chunk_origin_x, placement.spacing);
            let region_origin_z = floor_div(chunk_origin_z, placement.spacing);
            for region_x_offset in -radius..=radius {
                for region_z_offset in -radius..=radius {
                    if region_x_offset.abs() != radius && region_z_offset.abs() != radius {
                        continue;
                    }
                    let (chunk_x, chunk_z) = get_structure_chunk_in_region(
                        placement,
                        world_seed,
                        region_origin_x + region_x_offset,
                        region_origin_z + region_z_offset,
                        structure_set.placement.salt,
                    );
                    if !should_generate_structure(
                        &structure_set.placement,
                        &noise_generator.structure_calculator,
                        chunk_x,
                        chunk_z,
                        global_cache,
                    ) {
                        continue;
                    }

                    for &key in target_structures {
                        let start = global_cache.get_or_compute_structure_start(
                            key,
                            chunk_x,
                            chunk_z,
                            || {
                                let settings = noise_generator.settings;
                                let mut height_sampler = NoiseHeightSampler::new(noise_generator);
                                let mut biome_sampler = MultiNoiseSampler::generate(
                                    &noise_generator.base_router.multi_noise,
                                );
                                let biome_supplier: &dyn BiomeSupplier =
                                    &MultiNoiseBiomeSupplier::OVERWORLD;
                                let context = StructureGeneratorContext {
                                    seed: world_seed,
                                    chunk_x,
                                    chunk_z,
                                    random: create_chunk_random(world_seed, chunk_x, chunk_z),
                                    sea_level: settings.sea_level,
                                    min_y: (settings.shape.min_y as i32)
                                        .max(noise_generator.dimension.min_y),
                                    height: settings
                                        .shape
                                        .height
                                        .min(noise_generator.dimension.height as u16),
                                    height_sampler: Some(&mut height_sampler),
                                    structure_key: Some(key),
                                };
                                lazily_generate_structure(
                                    &key,
                                    Structure::get(&key),
                                    context,
                                    biome_supplier,
                                    &mut biome_sampler,
                                )
                            },
                        );
                        let Some(_start) = start else {
                            continue;
                        };
                        // Vanilla getLocatePos: chunkPos.getMinBlockX(), 0, chunkPos.getMinBlockZ()
                        // + the set's `locateOffset` (buried treasure: 9, 0, 9).
                        let locate_offset = locate_offset_for_set(structure_set);
                        let locate_x = (chunk_x << 4) + locate_offset;
                        let locate_z = (chunk_z << 4) + locate_offset;
                        let position = BlockPos::new(locate_x, 0, locate_z);
                        let dx = f64::from(position.0.x - origin.0.x);
                        let dz = f64::from(position.0.z - origin.0.z);
                        let found = FoundStructure {
                            pos: position,
                            distance_sq: dx * dx + dz * dz,
                        };
                        if nearest
                            .as_ref()
                            .is_none_or(|(current, _)| found.distance_sq < current.distance_sq)
                        {
                            nearest = Some((found, key));
                        }
                        if first_in_each_placement {
                            continue 'placement;
                        }
                    }
                }
            }
        }
        if let Some((found, key)) = nearest {
            return Some((found.pos, key));
        }
    }
    None
}

fn find_nearest_concentric(
    origin: BlockPos,
    // Kept for potential future bounds / distance validation.
    _rings: &ConcentricRingsStructurePlacement,
    global_cache: &GlobalStructureCache,
) -> ConcentricSearch {
    // No block, callers run in server tasks and the tick, which shutdown waits on
    let strongholds = match global_cache.try_get_stronghold_chunks() {
        StrongholdLayout::Ready(strongholds) => strongholds,
        StrongholdLayout::Pending => return ConcentricSearch::Pending,
        StrongholdLayout::Failed => return ConcentricSearch::Done(None),
    };

    let ox = origin.0.x as f64;
    let oz = origin.0.z as f64;

    strongholds
        .iter()
        .map(|(cx, cz)| {
            // Vanilla getLocatePos: chunkPos.getMinBlockX(), 0, chunkPos.getMinBlockZ()
            let bx = cx << 4;
            let bz = cz << 4;
            let dx = bx as f64 - ox;
            let dz = bz as f64 - oz;
            FoundStructure {
                pos: BlockPos::new(bx, 0, bz),
                distance_sq: dx * dx + dz * dz,
            }
        })
        .min_by(|a, b| a.distance_sq.total_cmp(&b.distance_sq))
        .map_or(ConcentricSearch::Done(None), |found| {
            ConcentricSearch::Done(Some(found))
        })
}

/// Outcome of a stronghold lookup: the ring positions may still be computing.
enum ConcentricSearch {
    Pending,
    Done(Option<FoundStructure>),
}

fn find_nearest_random_spread_at_radius(
    origin: BlockPos,
    chunk_origin_x: i32,
    chunk_origin_z: i32,
    radius: i32,
    world_seed: i64,
    placement: &RandomSpreadStructurePlacement,
    salt: u32,
) -> Option<FoundStructure> {
    let spacing = placement.spacing;
    let ox = origin.0.x as f64;
    let oz = origin.0.z as f64;

    let mut best: Option<FoundStructure> = None;

    for rx_off in -radius..=radius {
        for rz_off in -radius..=radius {
            if rx_off.abs() != radius && rz_off.abs() != radius {
                continue;
            }

            let rx = floor_div(chunk_origin_x, spacing) + rx_off;
            let rz = floor_div(chunk_origin_z, spacing) + rz_off;

            let (struct_cx, struct_cz) =
                get_structure_chunk_in_region(placement, world_seed, rx, rz, salt);

            // Vanilla getLocatePos: chunkPos.getMinBlockX(), 0, chunkPos.getMinBlockZ()
            let locate_offset = locate_offset_for_placement(placement);
            let bx = (struct_cx << 4) + locate_offset;
            let bz = (struct_cz << 4) + locate_offset;
            let dx = bx as f64 - ox;
            let dz = bz as f64 - oz;
            let dist_sq = dx * dx + dz * dz;

            if best.as_ref().is_none_or(|b| dist_sq < b.distance_sq) {
                best = Some(FoundStructure {
                    pos: BlockPos::new(bx, 0, bz),
                    distance_sq: dist_sq,
                });
            }
        }
    }

    best
}

// ══════════════════════════════════════════════════════════════════════
// Structure spawn overrides (vanilla `NaturalSpawner.mobsAt`)
// ══════════════════════════════════════════════════════════════════════

/// The mob categories a structure spawn override can name, in `MobCategory` id order.
const SPAWN_OVERRIDE_CATEGORIES: &[&str] = &[
    "monster",
    "creature",
    "ambient",
    "axolotls",
    "underground_water_creature",
    "water_creature",
    "water_ambient",
    "misc",
];

/// For each category, the `(structure set index, structure)` pairs whose
/// structure declares a spawn override for it, computed once from the
/// generated structure data.
fn structures_with_spawn_overrides() -> &'static [(&'static str, Vec<(usize, StructureKeys)>)] {
    static CACHED: OnceLock<Vec<(&'static str, Vec<(usize, StructureKeys)>)>> = OnceLock::new();
    CACHED.get_or_init(|| {
        SPAWN_OVERRIDE_CATEGORIES
            .iter()
            .map(|&category| {
                let mut list = Vec::new();
                for (set_index, set) in StructureSet::ALL.iter().enumerate() {
                    for entry in set.structures {
                        if Structure::get(&entry.structure)
                            .spawn_overrides
                            .iter()
                            .any(|r#override| r#override.category == category)
                        {
                            list.push((set_index, entry.structure));
                        }
                    }
                }
                (category, list)
            })
            .collect()
    })
}

/// The structures that may override `category` spawns, as
/// `(structure set index, structure)` pairs. Order follows `StructureSet::ALL`;
/// no two override structures can contain the same position in vanilla data
/// (monuments and outposts never overlap, fortresses are Nether-only, …), so
/// the order only breaks ties that cannot happen.
fn override_candidates(category: &str) -> &'static [(usize, StructureKeys)] {
    structures_with_spawn_overrides()
        .iter()
        .find(|(name, _)| *name == category)
        .map_or(&[], |(_, list)| list)
}

/// Whether the generated structure instance `start` contains `pos` for the
/// purposes of its spawn override. `Piece` boxes (nether fortresses, swamp
/// huts) only match inside one of the instance's pieces; `Full` boxes
/// (ocean monuments, pillager outposts) match anywhere in the structure.
fn start_contains(
    start: &crate::generation::structure::structures::StructurePosition,
    r#override: &SpawnOverride,
    pos: &BlockPos,
) -> bool {
    let mut collector = start
        .collector
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if collector.is_empty() {
        return false;
    }
    match r#override.bounding_box {
        BoundingBoxType::Full => collector
            .get_bounding_box()
            .contains(pos.0.x, pos.0.y, pos.0.z),
        BoundingBoxType::Piece => collector
            .pieces
            .iter()
            .any(|piece| piece.bounding_box().contains(pos.0.x, pos.0.y, pos.0.z)),
    }
}

/// Vanilla `NaturalSpawner.mobsAt`'s structure branch: the spawn override
/// list that applies to `category` at `pos`, if a generated structure with an
/// override for that category contains the position.
///
/// Structure lists take priority over the biome's list: inside a nether
/// fortress only blazes, wither skeletons, magma cubes, zombified piglins and
/// skeletons spawn as monsters; a swamp hut spawns witches and cats; an ocean
/// monument spawns guardians and blocks axolotls; an ancient city's empty
/// overrides block every category.
///
/// Returns `None` for non-noise generators (flat worlds without structures)
/// and for positions no overriding structure contains.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn structure_spawn_list_at(
    pos: BlockPos,
    category: &str,
    generator: &WorldGenerator,
) -> Option<&'static [SpawnEntry]> {
    let WorldGenerator::Noise(noise_generator) = generator else {
        return None;
    };
    let seed = noise_generator.random_config.seed as i64;
    let global_cache = &noise_generator.global_structure_cache;
    let chunk_x = pos.0.x >> 4;
    let chunk_z = pos.0.z >> 4;

    // Match the context the generator itself used when it placed these starts,
    // so the shared `GlobalStructureCache` entries stay consistent.
    let settings = noise_generator.settings;
    let chunk_min_y = (settings.shape.min_y as i32).max(noise_generator.dimension.min_y);
    let chunk_height = settings
        .shape
        .height
        .min(noise_generator.dimension.height as u16);
    let biome_supplier: &dyn crate::biome::BiomeSupplier = &noise_generator.biome_supplier;
    let mut height_sampler: Option<
        crate::generation::structure::height_sampler::GeneratorHeightSampler,
    > = None;
    let mut multi_noise_sampler: Option<MultiNoiseSampler> = None;

    let mut candidates: Vec<(i32, i32)> = Vec::new();

    for &(set_index, key) in override_candidates(category) {
        if !noise_generator.enabled_structure_sets.contains(&set_index) {
            continue;
        }
        let set = &StructureSet::ALL[set_index];
        // Every structure with spawn overrides is placed by a random-spread
        // set; concentric rings (strongholds) declare no overrides.
        let StructurePlacementType::RandomSpread(spread) = &set.placement.placement_type else {
            continue;
        };

        // Candidate start chunks are the same ±8-chunk window the generator's
        // structure references use: no vanilla structure extends further from
        // its start chunk.
        candidates.clear();
        let min_rx = floor_div(chunk_x - 8, spread.spacing);
        let max_rx = floor_div(chunk_x + 8, spread.spacing);
        let min_rz = floor_div(chunk_z - 8, spread.spacing);
        let max_rz = floor_div(chunk_z + 8, spread.spacing);
        for rx in min_rx..=max_rx {
            for rz in min_rz..=max_rz {
                let (candidate_x, candidate_z) =
                    get_structure_chunk_in_region(spread, seed, rx, rz, set.placement.salt);
                if (candidate_x - chunk_x).abs() <= 8 && (candidate_z - chunk_z).abs() <= 8 {
                    candidates.push((candidate_x, candidate_z));
                }
            }
        }

        for &(candidate_chunk_x, candidate_chunk_z) in &candidates {
            if !should_generate_structure(
                &set.placement,
                &noise_generator.structure_calculator,
                candidate_chunk_x,
                candidate_chunk_z,
                global_cache,
            ) {
                continue;
            }

            let entries = if set.structures.len() == 1 {
                set.structures.to_vec()
            } else {
                crate::ProtoChunk::weighted_structure_order(
                    set.structures,
                    noise_generator.random_config.seed,
                    candidate_chunk_x,
                    candidate_chunk_z,
                )
            };

            for entry in entries {
                let start = global_cache.get_or_compute_structure_start(
                    entry.structure,
                    candidate_chunk_x,
                    candidate_chunk_z,
                    || {
                        let hs = height_sampler.get_or_insert_with(|| {
                            crate::generation::structure::height_sampler::GeneratorHeightSampler::for_generator(
                                noise_generator,
                            )
                        });
                        let mns = multi_noise_sampler.get_or_insert_with(|| {
                            MultiNoiseSampler::generate(&noise_generator.base_router.multi_noise)
                        });
                        let context = crate::generation::structure::structures::StructureGeneratorContext {
                            seed,
                            chunk_x: candidate_chunk_x,
                            chunk_z: candidate_chunk_z,
                            random: crate::generation::structure::structures::create_chunk_random(
                                seed,
                                candidate_chunk_x,
                                candidate_chunk_z,
                            ),
                            sea_level: settings.sea_level,
                            min_y: chunk_min_y,
                            height: chunk_height,
                            height_sampler: Some(hs),
                            structure_key: Some(entry.structure),
                        };
                        crate::generation::structure::lazily_generate_structure(
                            &entry.structure,
                            Structure::get(&entry.structure),
                            context,
                            biome_supplier,
                            mns,
                        )
                    },
                );

                // The first entry in weighted order that produces a start owns
                // this candidate chunk — a bastion there means no fortress.
                if let Some(start) = start {
                    if entry.structure == key
                        && let Some(r#override) = Structure::get(&key)
                            .spawn_overrides
                            .iter()
                            .find(|r#override| r#override.category == category)
                        && start_contains(&start, r#override, &pos)
                    {
                        return Some(r#override.spawns);
                    }
                    break;
                }
            }
        }
    }

    None
}

/// Index into [`StructureSet::ALL`] of the set a structure belongs to, only
/// when that set is enabled for the generator's dimension.
fn enabled_set_containing(
    generator: &super::VanillaGenerator,
    key: StructureKeys,
) -> Option<usize> {
    StructureSet::ALL
        .iter()
        .position(|set| set.structures.iter().any(|entry| entry.structure == key))
        .filter(|&set_index| generator.enabled_structure_sets.contains(&set_index))
}

/// Vanilla `StructureManager.structureHasPieceAt`: a piece of the structure
/// start's bounding box contains the position.
fn structure_has_piece_at(
    pos: &BlockPos,
    start: &crate::generation::structure::structures::StructurePosition,
) -> bool {
    let collector = start
        .collector
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    collector.pieces.iter().any(|piece| {
        let bb = piece.bounding_box();
        pos.0.x >= bb.min.x
            && pos.0.x <= bb.max.x
            && pos.0.y >= bb.min.y
            && pos.0.y <= bb.max.y
            && pos.0.z >= bb.min.z
            && pos.0.z <= bb.max.z
    })
}

/// Vanilla `StructureManager.getStructureWithPieceAt(pos, structures)`:
/// true when any of the wanted structures starts near enough that one of its
/// pieces' bounding boxes contains the position.
///
/// Vanilla reads the structure starts and references stored per chunk; the
/// generated chunks do not carry that data, so this recomputes the same
/// deterministic starts through the global structure cache (the identical
/// computation `ProtoChunk::set_structure_references` uses, memoized) and
/// applies the piece-bounding-box check against the queried position.
#[must_use]
pub fn structure_at_position(
    pos: BlockPos,
    wanted: &[StructureKeys],
    generator: &WorldGenerator,
) -> bool {
    use crate::{
        biome::MultiNoiseBiomeSupplier,
        generation::structure::{
            height_sampler::NoiseHeightSampler,
            lazily_generate_structure,
            structures::{StructureGeneratorContext, create_chunk_random},
        },
    };
    use rocketmc_data::structures::Structure;

    let WorldGenerator::Noise(noise_generator) = generator else {
        return false;
    };
    let chunk_x = pos.0.x >> 4;
    let chunk_z = pos.0.z >> 4;
    let world_seed = noise_generator.random_config.seed as i64;
    let global_cache = &noise_generator.global_structure_cache;
    let calculator = &noise_generator.structure_calculator;

    let mut scans: Vec<(&StructureSet, Vec<StructureKeys>)> = Vec::new();
    for key in wanted {
        let Some(set_index) = enabled_set_containing(noise_generator, *key) else {
            continue;
        };
        if let Some((_, keys)) = scans
            .iter_mut()
            .find(|(set, _)| std::ptr::eq(*set, &raw const StructureSet::ALL[set_index]))
        {
            if !keys.contains(key) {
                keys.push(*key);
            }
        } else {
            scans.push((&StructureSet::ALL[set_index], vec![*key]));
        }
    }

    let settings = noise_generator.settings;
    let min_y = (settings.shape.min_y as i32).max(noise_generator.dimension.min_y);
    let height = settings
        .shape
        .height
        .min(noise_generator.dimension.height as u16);
    let mut height_sampler: Option<NoiseHeightSampler> = None;
    let mut biome_sampler: Option<MultiNoiseSampler> = None;

    let mut candidates: Vec<(i32, i32)> = Vec::new();
    for (set, keys) in scans {
        candidates.clear();
        match &set.placement.placement_type {
            StructurePlacementType::RandomSpread(spread) => {
                // The reference radius (8 chunks) matches
                // `ProtoChunk::set_structure_references`: pieces of a start
                // anchored up to 8 chunks away can reach this position.
                let min_rx = floor_div(chunk_x - 8, spread.spacing);
                let max_rx = floor_div(chunk_x + 8, spread.spacing);
                let min_rz = floor_div(chunk_z - 8, spread.spacing);
                let max_rz = floor_div(chunk_z + 8, spread.spacing);
                for rx in min_rx..=max_rx {
                    for rz in min_rz..=max_rz {
                        let (cx, cz) = get_structure_chunk_in_region(
                            spread,
                            world_seed,
                            rx,
                            rz,
                            set.placement.salt,
                        );
                        if (cx - chunk_x).abs() <= 8 && (cz - chunk_z).abs() <= 8 {
                            candidates.push((cx, cz));
                        }
                    }
                }
            }
            StructurePlacementType::ConcentricRings(placement) => {
                global_cache.collect_strongholds_in_range(
                    world_seed,
                    placement,
                    chunk_x,
                    chunk_z,
                    8,
                    &mut candidates,
                );
            }
        }

        for (candidate_chunk_x, candidate_chunk_z) in &candidates {
            if !should_generate_structure(
                &set.placement,
                calculator,
                *candidate_chunk_x,
                *candidate_chunk_z,
                global_cache,
            ) {
                continue;
            }

            let entries = if set.structures.len() == 1 {
                set.structures.to_vec()
            } else {
                crate::ProtoChunk::weighted_structure_order(
                    set.structures,
                    noise_generator.random_config.seed,
                    *candidate_chunk_x,
                    *candidate_chunk_z,
                )
            };

            for entry in entries {
                let start = global_cache.get_or_compute_structure_start(
                    entry.structure,
                    *candidate_chunk_x,
                    *candidate_chunk_z,
                    || {
                        let hs = height_sampler
                            .get_or_insert_with(|| NoiseHeightSampler::new(noise_generator));
                        let mns = biome_sampler.get_or_insert_with(|| {
                            MultiNoiseSampler::generate(&noise_generator.base_router.multi_noise)
                        });
                        let context = StructureGeneratorContext {
                            seed: world_seed,
                            chunk_x: *candidate_chunk_x,
                            chunk_z: *candidate_chunk_z,
                            random: create_chunk_random(
                                world_seed,
                                *candidate_chunk_x,
                                *candidate_chunk_z,
                            ),
                            sea_level: settings.sea_level,
                            min_y,
                            height,
                            height_sampler: Some(hs),
                            structure_key: Some(entry.structure),
                        };
                        lazily_generate_structure(
                            &entry.structure,
                            Structure::get(&entry.structure),
                            context,
                            &MultiNoiseBiomeSupplier::OVERWORLD,
                            mns,
                        )
                    },
                );
                let Some(start) = start else {
                    continue;
                };
                // One structure per placement anchor: if the winner is one of
                // the wanted ones and a piece contains the position, the
                // predicate matches.
                if keys.contains(&entry.structure) && structure_has_piece_at(&pos, &start) {
                    return true;
                }
                break;
            }
        }
    }

    false
}

#[cfg(test)]
mod nether_fortress_spawn_tests {
    use super::*;
    use crate::generation::get_world_gen;
    use rocketmc_data::dimension::Dimension;
    use rocketmc_util::world_seed::Seed;

    /// Regression test for the "wither skeletons never spawn" report: the
    /// fortress spawn override must resolve for a real generated fortress and
    /// must list wither skeletons (along with blazes, zombified piglins,
    /// skeletons and magma cubes — the vanilla fortress monster list).
    #[test]
    fn fortress_spawn_override_lists_wither_skeletons() {
        let world_gen = get_world_gen(
            Seed(12_345),
            Dimension::THE_NETHER,
            false,
            Vec::new(),
            String::new(),
        );
        let WorldGenerator::Noise(noise_generator) = &*world_gen else {
            panic!("nether world gen must be a noise generator");
        };

        let set_index = StructureSet::ALL
            .iter()
            .position(|set| {
                set.structures
                    .iter()
                    .any(|entry| entry.structure == StructureKeys::Fortress)
            })
            .expect("nether_complexes structure set must exist");
        assert!(
            noise_generator.enabled_structure_sets.contains(&set_index),
            "nether_complexes must be enabled in the nether"
        );
        let set = &StructureSet::ALL[set_index];
        let StructurePlacementType::RandomSpread(spread) = &set.placement.placement_type else {
            panic!("nether_complexes must use a random-spread placement");
        };

        let seed = noise_generator.random_config.seed as i64;
        let global_cache = &noise_generator.global_structure_cache;

        let mut fortress_probe: Option<BlockPos> = None;
        'outer: for rx in 0..16 {
            for rz in 0..16 {
                let (candidate_x, candidate_z) =
                    get_structure_chunk_in_region(spread, seed, rx, rz, set.placement.salt);
                if !should_generate_structure(
                    &set.placement,
                    &noise_generator.structure_calculator,
                    candidate_x,
                    candidate_z,
                    global_cache,
                ) {
                    continue;
                }
                let entries = crate::ProtoChunk::weighted_structure_order(
                    set.structures,
                    noise_generator.random_config.seed,
                    candidate_x,
                    candidate_z,
                );
                // The first entry in weighted order that produces a start owns
                // the chunk; a bastion there means no fortress.
                for entry in entries {
                    let start = global_cache.get_or_compute_structure_start(
                        entry.structure,
                        candidate_x,
                        candidate_z,
                        || {
                            let mut hs = crate::generation::structure::height_sampler::GeneratorHeightSampler::for_generator(
                                noise_generator,
                            );
                            let mut mns =
                                MultiNoiseSampler::generate(&noise_generator.base_router.multi_noise);
                            let context = crate::generation::structure::structures::StructureGeneratorContext {
                                seed,
                                chunk_x: candidate_x,
                                chunk_z: candidate_z,
                                random: crate::generation::structure::structures::create_chunk_random(
                                    seed, candidate_x, candidate_z,
                                ),
                                sea_level: noise_generator.settings.sea_level,
                                min_y: noise_generator.dimension.min_y,
                                height: noise_generator
                                    .settings
                                    .shape
                                    .height
                                    .min(noise_generator.dimension.height as u16),
                                height_sampler: Some(&mut hs
                                    as &mut dyn crate::generation::structure::structures::HeightSampler),
                                structure_key: Some(entry.structure),
                            };
                            crate::generation::structure::lazily_generate_structure(
                                &entry.structure,
                                Structure::get(&entry.structure),
                                context,
                                &noise_generator.biome_supplier,
                                &mut mns,
                            )
                        },
                    );
                    if entry.structure != StructureKeys::Fortress {
                        break;
                    }
                    if let Some(start) = start {
                        let collector = start
                            .collector
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if let Some(piece) = collector.pieces.first() {
                            let box_ = piece.bounding_box();
                            fortress_probe = Some(BlockPos::new(
                                (box_.min.x + box_.max.x) / 2,
                                (box_.min.y + box_.max.y) / 2,
                                (box_.min.z + box_.max.z) / 2,
                            ));
                        }
                        break 'outer;
                    }
                    break;
                }
            }
        }

        let Some(probe) = fortress_probe else {
            // Not a spawn-list failure: this seed simply produced no fortress
            // in the scanned region (bastions took the starts).
            return;
        };

        let Some(spawns) = structure_spawn_list_at(probe, "monster", &world_gen) else {
            panic!("fortress spawn override did not resolve at {probe:?}");
        };
        let names: Vec<&str> = spawns.iter().map(|entry| entry.entity_type).collect();
        for expected in [
            "minecraft:wither_skeleton",
            "minecraft:blaze",
            "minecraft:zombified_piglin",
            "minecraft:skeleton",
            "minecraft:magma_cube",
        ] {
            assert!(
                names.contains(&expected),
                "fortress monster list is missing {expected}: {names:?}"
            );
        }
    }
}
