use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use rocketmc_util::{math::position::BlockPos, random::RandomGenerator};

use super::features::{
    bamboo::BambooFeature,
    basalt_columns::BasaltColumnsFeature,
    basalt_pillar::BasaltPillarFeature,
    block_column::BlockColumnFeature,
    block_pile::BlockPileFeature,
    blue_ice::BlueIceFeature,
    bonus_chest::BonusChestFeature,
    chorus_plant::ChorusPlantFeature,
    coral::{
        coral_claw::CoralClawFeature, coral_mushroom::CoralMushroomFeature,
        coral_tree::CoralTreeFeature,
    },
    delta_feature::DeltaFeatureFeature,
    desert_well::DesertWellFeature,
    disk::DiskFeature,
    drip_stone::{
        cluster::DripstoneClusterFeature, large::LargeDripstoneFeature,
        small::SmallDripstoneFeature,
    },
    end_gateway::EndGatewayFeature,
    end_island::EndIslandFeature,
    end_platform::EndPlatformFeature,
    end_podium::EndPodiumFeature,
    end_spike::EndSpikeFeature,
    fallen_tree::FallenTreeFeature,
    fill_layer::FillLayerFeature,
    forest_rock::ForestRockFeature,
    fossil::FossilFeature,
    freeze_top_layer::FreezeTopLayerFeature,
    geode::GeodeFeature,
    glowstone_blob::GlowstoneBlobFeature,
    huge_brown_mushroom::HugeBrownMushroomFeature,
    huge_fungus::HugeFungusFeature,
    huge_red_mushroom::HugeRedMushroomFeature,
    ice_spike::IceSpikeFeature,
    iceberg::IcebergFeature,
    kelp::KelpFeature,
    lake::LakeFeature,
    monster_room::DungeonFeature,
    multiface_growth::MultifaceGrowthFeature,
    nether_forest_vegetation::NetherForestVegetationFeature,
    netherrack_replace_blobs::ReplaceBlobsFeature,
    ore::OreFeature,
    overlay::OverlayFeature,
    projected_random_patchy_square::ProjectedRandomPatchySquareFeature,
    random_boolean_selector::RandomBooleanFeature,
    random_neighbor_spread::RandomNeighborSpreadFeature,
    random_patch::RandomPatchFeature,
    random_selector::RandomFeature,
    replace_single_block::ReplaceSingleBlockFeature,
    root_system::RootSystemFeature,
    scattered_ore::ScatteredOreFeature,
    sculk_patch::SculkPatchFeature,
    sea_pickle::SeaPickleFeature,
    seagrass::SeagrassFeature,
    sequence::SequenceFeature,
    simple_block::SimpleBlockFeature,
    simple_random_selector::SimpleRandomFeature,
    single_block_pillar::SingleBlockPillarFeature,
    spring_feature::SpringFeatureFeature,
    stepped_column_cluster::SteppedColumnClusterFeature,
    template::TemplateFeature,
    tree::TreeFeature,
    twisting_vines::TwistingVinesFeature,
    underwater_magma::UnderwaterMagmaFeature,
    vegetation_patch,
    vegetation_patch::VegetationPatchFeature,
    vines::VinesFeature,
    void_start_platform::VoidStartPlatformFeature,
    waterlogged_vegetation_patch,
    waterlogged_vegetation_patch::WaterloggedVegetationPatchFeature,
    weeping_vines::WeepingVinesFeature,
    weighted_random_selector::WeightedRandomFeature,
};
use crate::generation::proto_chunk::GenerationCache;
use crate::world::WorldPortalExt;

pub static CONFIGURED_FEATURES: LazyLock<
    HashMap<rocketmc_data::configured_feature::ConfiguredFeature, ConfiguredFeature>,
> = LazyLock::new(build_configured_features_with_26_3_sculk);

pub static BONE_MEAL_FEATURES: LazyLock<
    HashSet<rocketmc_data::configured_feature::ConfiguredFeature>,
> = LazyLock::new(|| {
    rocketmc_data::tag::get_tag_values(
        rocketmc_data::tag::RegistryKey::WorldgenConfiguredFeature,
        "minecraft:can_spawn_from_bone_meal",
    )
    .into_iter()
    .flatten()
    .filter_map(|name| rocketmc_data::configured_feature::ConfiguredFeature::from_name(name))
    .collect()
});

pub enum ConfiguredFeature {
    NoOp,
    Tree(Box<TreeFeature>),
    FallenTree(FallenTreeFeature),
    Flower(RandomPatchFeature),
    NoBonemealFlower(RandomPatchFeature),
    RandomPatch(RandomPatchFeature),
    BlockPile(BlockPileFeature),
    SpringFeature(SpringFeatureFeature),
    ChorusPlant(ChorusPlantFeature),
    ReplaceSingleBlock(ReplaceSingleBlockFeature),
    VoidStartPlatform(VoidStartPlatformFeature),
    DesertWell(DesertWellFeature),
    Fossil(FossilFeature),
    HugeRedMushroom(HugeRedMushroomFeature),
    HugeBrownMushroom(HugeBrownMushroomFeature),
    IceSpike(IceSpikeFeature),
    GlowstoneBlob(GlowstoneBlobFeature),
    FreezeTopLayer(FreezeTopLayerFeature),
    Vines(VinesFeature),
    BlockColumn(BlockColumnFeature),
    VegetationPatch(VegetationPatchFeature),
    WaterloggedVegetationPatch(WaterloggedVegetationPatchFeature),
    RootSystem(RootSystemFeature),
    MultifaceGrowth(MultifaceGrowthFeature),
    UnderwaterMagma(UnderwaterMagmaFeature),
    MonsterRoom(DungeonFeature),
    BlueIce(BlueIceFeature),
    Iceberg(IcebergFeature),
    ForestRock(ForestRockFeature),
    Disk(DiskFeature),
    Lake(LakeFeature),
    Ore(OreFeature),
    EndPlatform(EndPlatformFeature),
    EndPodium(EndPodiumFeature),
    EndSpike(EndSpikeFeature),
    EndIsland(EndIslandFeature),
    EndGateway(EndGatewayFeature),
    Seagrass(SeagrassFeature),
    Kelp(KelpFeature),
    CoralTree(CoralTreeFeature),
    CoralMushroom(CoralMushroomFeature),
    CoralClaw(CoralClawFeature),
    SeaPickle(SeaPickleFeature),
    SimpleBlock(SimpleBlockFeature),
    Bamboo(BambooFeature),
    HugeFungus(HugeFungusFeature),
    NetherForestVegetation(NetherForestVegetationFeature),
    WeepingVines(WeepingVinesFeature),
    TwistingVines(TwistingVinesFeature),
    BasaltColumns(BasaltColumnsFeature),
    DeltaFeature(DeltaFeatureFeature),
    NetherrackReplaceBlobs(ReplaceBlobsFeature),
    FillLayer(FillLayerFeature),
    BonusChest(BonusChestFeature),
    BasaltPillar(BasaltPillarFeature),
    ScatteredOre(ScatteredOreFeature),
    RandomSelector(RandomFeature),
    SimpleRandomSelector(SimpleRandomFeature),
    WeightedRandomSelector(WeightedRandomFeature),
    RandomBooleanSelector(RandomBooleanFeature),
    Geode(Box<GeodeFeature>),
    DripstoneCluster(DripstoneClusterFeature),
    LargeDripstone(LargeDripstoneFeature),
    PointedDripstone(SmallDripstoneFeature),
    SculkPatch(SculkPatchFeature),
    Overlay(OverlayFeature),
    ProjectedRandomPatchySquare(ProjectedRandomPatchySquareFeature),
    RandomNeighborSpread(RandomNeighborSpreadFeature),
    SingleBlockPillar(SingleBlockPillarFeature),
    SteppedColumnCluster(SteppedColumnClusterFeature),
    Sequence(SequenceFeature),
    Template(TemplateFeature),
}

// Yes this may look ugly and you wonder why this is hard coded, but it makes sense to hardcode since we have to add logic for these in code

impl ConfiguredFeature {
    #[expect(clippy::too_many_arguments)]
    #[expect(clippy::too_many_lines)]
    pub fn generate<T: GenerationCache>(
        &self,
        chunk: &mut T,
        block_registry: &dyn WorldPortalExt,
        min_y: i8,
        height: u16,
        feature_name: rocketmc_data::placed_feature::PlacedFeature, // This placed feature
        random: &mut RandomGenerator,
        pos: BlockPos,
    ) -> bool {
        match self {
            Self::NetherrackReplaceBlobs(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::NetherForestVegetation(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::VegetationPatch(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::WaterloggedVegetationPatch(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::PointedDripstone(feature) => feature.generate(chunk, random, pos),
            Self::CoralMushroom(_feature) => CoralMushroomFeature::generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::CoralTree(_feature) => CoralTreeFeature::generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::CoralClaw(_feature) => {
                CoralClawFeature::generate(chunk, block_registry, random, pos)
            }
            Self::EndPlatform(_feature) => EndPlatformFeature::generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::EndPodium(feature) => feature.generate(chunk, pos),
            Self::EndSpike(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::SpringFeature(feature) => feature.generate(block_registry, chunk, random, pos),
            Self::SimpleBlock(feature) => feature.generate(block_registry, chunk, random, pos),
            Self::RandomPatch(feature)
            | Self::Flower(feature)
            | Self::NoBonemealFlower(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::DesertWell(_feature) => {
                DesertWellFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::Fossil(feature) => feature.generate(chunk, min_y, height, random, pos),
            Self::Bamboo(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::BlockColumn(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::RandomBooleanSelector(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::Tree(feature) => feature.generate(block_registry, chunk, random, pos),
            Self::RandomSelector(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::SimpleRandomSelector(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::WeightedRandomSelector(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::Vines(_feature) => VinesFeature::generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::Seagrass(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::TwistingVines(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::UnderwaterMagma(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::SeaPickle(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::Geode(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::Kelp(_feature) => {
                KelpFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::Ore(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::ScatteredOre(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::MonsterRoom(_feature) => {
                DungeonFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::BlueIce(_feature) => BlueIceFeature::generate(chunk, random, pos),
            Self::GlowstoneBlob(_feature) => {
                GlowstoneBlobFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::Disk(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::Lake(feature) => feature.generate(block_registry, chunk, random, pos),
            Self::BasaltColumns(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::BasaltPillar(_feature) => BasaltPillarFeature::generate(chunk, random, pos),
            Self::ForestRock(feature) => feature.generate(chunk, random, pos),
            Self::FreezeTopLayer(_feature) => {
                FreezeTopLayerFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::IceSpike(_feature) => {
                IceSpikeFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::Iceberg(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::ChorusPlant(_feature) => {
                ChorusPlantFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::EndIsland(_feature) => {
                EndIslandFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::SculkPatch(feature) => feature.generate(block_registry, chunk, random, pos),
            Self::RootSystem(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::BonusChest(_feature) => {
                BonusChestFeature::generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::DeltaFeature(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::BlockPile(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::DripstoneCluster(feature) => feature.generate(chunk, pos),
            Self::LargeDripstone(feature) => feature.generate(chunk, random, pos),
            Self::EndGateway(feature) => feature.generate(chunk, pos),
            Self::FillLayer(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::FallenTree(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::HugeBrownMushroom(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::HugeFungus(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::HugeRedMushroom(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::MultifaceGrowth(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::ReplaceSingleBlock(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::VoidStartPlatform(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::WeepingVines(feature) => {
                feature.generate(chunk, min_y, height, feature_name, random, pos)
            }
            Self::Overlay(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::ProjectedRandomPatchySquare(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::RandomNeighborSpread(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::SingleBlockPillar(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::SteppedColumnCluster(feature) => {
                feature.generate(chunk, block_registry, random, pos)
            }
            Self::Sequence(feature) => feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                feature_name,
                random,
                pos,
            ),
            Self::Template(feature) => feature.generate(chunk, min_y, height, random, pos),
            Self::NoOp => false,
        }
    }
}

// generated code is now placed alongside other codegen outputs
// in `src/generated` so we don’t hide it deep under `generation/feature`.
include!("../../../../rocketmc-data/src/generated/configured_features_generated.rs");

/// The checked-in registry is generated from datapack JSON, but the 26.3
/// sculk-patch sequence entries were emitted as `NoOp` by older generated
/// output. Keep the generated file untouched and supply the two current 26.3
/// feature graphs at runtime until codegen is regenerated in a Rust toolchain
/// environment.
fn build_configured_features_with_26_3_sculk()
-> HashMap<rocketmc_data::configured_feature::ConfiguredFeature, ConfiguredFeature> {
    use rocketmc_data::{Block, BlockDirection};
    use rocketmc_util::math::{
        int_provider::{IntProvider, NormalIntProvider, UniformIntProvider},
        vector3::Vector3,
    };

    use crate::{
        block::BlockStateCodec,
        generation::{
            block_predicate::{
                AllOfBlockPredicate, BlockPredicate, HasSturdyFacePredicate,
                MatchingBlockTagPredicate, OffsetBlocksBlockPredicate,
            },
            block_state_provider::{BlockStateProvider, SimpleStateProvider},
            feature::{
                features::{
                    overlay::OverlayFeature, sculk_patch::SculkPatchFeature,
                    sequence::SequenceFeature, simple_block::SimpleBlockFeature,
                },
                placed_features::{
                    BlockFilterPlacementModifier, CountPlacementModifier, Feature,
                    OffsetPlacementModifier, PlacedFeature, PlacedFeatureWrapper,
                    PlacementModifier, RandomChancePlacementModifier,
                },
            },
        },
    };

    const fn sculk_patch() -> ConfiguredFeature {
        ConfiguredFeature::SculkPatch(SculkPatchFeature {
            charge_count: 10,
            amount_per_charge: 32,
            spread_attempts: 64,
            growth_rounds: 0,
            spread_rounds: 1,
            // These fields were removed from the 26.3 datapack schema. The
            // separate sequence children below perform catalyst/shrieker work.
            extra_rare_growths: IntProvider::Constant(0),
            catalyst_chance: 0.0,
        })
    }

    fn simple_block(block: &'static Block, properties: &[(&str, &str)]) -> ConfiguredFeature {
        let mut state_properties = std::collections::HashMap::new();
        for (key, value) in properties {
            state_properties.insert((*key).to_string(), (*value).to_string());
        }
        let state = BlockStateCodec {
            name: block,
            properties: (!state_properties.is_empty()).then_some(state_properties),
        }
        .get_state();
        ConfiguredFeature::SimpleBlock(SimpleBlockFeature {
            to_place: BlockStateProvider::Simple(SimpleStateProvider { state }),
            schedule_tick: None,
        })
    }

    fn direct(
        feature: ConfiguredFeature,
        placement: Vec<PlacementModifier>,
    ) -> PlacedFeatureWrapper {
        PlacedFeatureWrapper::Direct(PlacedFeature {
            feature: Feature::Inlined(Box::new(feature)),
            placement,
        })
    }

    const fn sturdy_floor_filter() -> PlacementModifier {
        PlacementModifier::BlockPredicateFilter(BlockFilterPlacementModifier {
            predicate: BlockPredicate::HasSturdyFace(HasSturdyFacePredicate {
                offset: OffsetBlocksBlockPredicate {
                    offset: Some(Vector3::new(0, -1, 0)),
                },
                direction: BlockDirection::Up,
            }),
        })
    }

    fn catalyst() -> PlacedFeatureWrapper {
        direct(
            simple_block(&Block::SCULK_CATALYST, &[("bloom", "false")]),
            vec![
                PlacementModifier::RandomChance(RandomChancePlacementModifier { chance: 0.5 }),
                sturdy_floor_filter(),
            ],
        )
    }

    fn shrieker() -> PlacedFeatureWrapper {
        let uniform = |min_inclusive, max_inclusive| {
            IntProvider::Object(NormalIntProvider::Uniform(UniformIntProvider {
                min_inclusive,
                max_inclusive,
            }))
        };
        direct(
            simple_block(
                &Block::SCULK_SHRIEKER,
                &[
                    ("can_summon", "true"),
                    ("shrieking", "false"),
                    ("waterlogged", "false"),
                ],
            ),
            vec![
                PlacementModifier::Count(CountPlacementModifier {
                    count: uniform(1, 3),
                }),
                PlacementModifier::Offset(OffsetPlacementModifier {
                    x: uniform(-2, 2),
                    y: uniform(-2, 2),
                    z: uniform(-2, 2),
                }),
                PlacementModifier::BlockPredicateFilter(BlockFilterPlacementModifier {
                    predicate: BlockPredicate::AllOf(AllOfBlockPredicate {
                        predicates: vec![
                            BlockPredicate::MatchingBlockTag(MatchingBlockTagPredicate {
                                offset: OffsetBlocksBlockPredicate { offset: None },
                                tag: rocketmc_data::tag::Block::MINECRAFT_AIR,
                            }),
                            BlockPredicate::HasSturdyFace(HasSturdyFacePredicate {
                                offset: OffsetBlocksBlockPredicate {
                                    offset: Some(Vector3::new(0, -1, 0)),
                                },
                                direction: BlockDirection::Up,
                            }),
                        ],
                    }),
                }),
            ],
        )
    }

    let mut map = build_configured_features();
    map.insert(
        rocketmc_data::configured_feature::ConfiguredFeature::SculkPatchDeepDark,
        ConfiguredFeature::Sequence(SequenceFeature {
            features: vec![direct(sculk_patch(), Vec::new()), catalyst()],
        }),
    );
    map.insert(
        rocketmc_data::configured_feature::ConfiguredFeature::SculkPatchAncientCity,
        ConfiguredFeature::Sequence(SequenceFeature {
            features: vec![
                direct(sculk_patch(), Vec::new()),
                direct(
                    ConfiguredFeature::Overlay(OverlayFeature {
                        features: vec![catalyst(), shrieker()],
                    }),
                    Vec::new(),
                ),
            ],
        }),
    );
    map
}

#[cfg(test)]
mod tests {
    use super::{BONE_MEAL_FEATURES, CONFIGURED_FEATURES, ConfiguredFeature};
    use rocketmc_util::{
        math::position::BlockPos,
        random::{RandomGenerator, xoroshiro128::Xoroshiro},
    };

    #[test]
    fn vanilla_26_3_sculk_features_resolve_to_their_sequence_graphs() {
        use crate::generation::feature::placed_features::{
            Feature as PlacedFeatureKind, PLACED_FEATURES, PlacedFeatureWrapper,
        };
        use rocketmc_data::{
            configured_feature::ConfiguredFeature as FeatureKey,
            placed_feature::PlacedFeature as PlacedFeatureKey,
        };

        let Some(ConfiguredFeature::Sequence(deep_dark)) =
            CONFIGURED_FEATURES.get(&FeatureKey::SculkPatchDeepDark)
        else {
            panic!("26.3 deep-dark sculk feature must be a sequence, not NoOp");
        };
        assert_eq!(deep_dark.features.len(), 2);

        let Some(ConfiguredFeature::Sequence(ancient_city)) =
            CONFIGURED_FEATURES.get(&FeatureKey::SculkPatchAncientCity)
        else {
            panic!("26.3 Ancient City sculk feature must be a sequence, not NoOp");
        };
        assert_eq!(ancient_city.features.len(), 2);
        let Some(PlacedFeatureWrapper::Direct(overlay_placed)) = ancient_city.features.get(1)
        else {
            panic!("Ancient City sequence must contain its inline overlay");
        };
        let PlacedFeatureKind::Inlined(overlay_configured) = &overlay_placed.feature else {
            panic!("Ancient City overlay must be inline");
        };
        let ConfiguredFeature::Overlay(overlay) = overlay_configured.as_ref() else {
            panic!("Ancient City second sequence child must be an overlay");
        };
        assert_eq!(
            overlay.features.len(),
            2,
            "overlay must place catalyst and shrieker"
        );

        let Some(city_placed) = PLACED_FEATURES.get(&PlacedFeatureKey::SculkPatchAncientCity)
        else {
            panic!("Ancient City placed feature must be registered");
        };
        assert!(matches!(
            &city_placed.feature,
            PlacedFeatureKind::Named(FeatureKey::SculkPatchAncientCity)
        ));
    }

    /// Ancient City shriekers are not part of the city templates: they come
    /// from this feature (`sculk_patch_ancient_city`). Run it on a flat cave
    /// floor and check that summoning shriekers actually appear.
    #[test]
    fn ancient_city_sculk_feature_places_summoning_shriekers() {
        use crate::generation::feature::placed_features::PLACED_FEATURES;
        use crate::generation::get_world_gen;
        use crate::generation::proto_chunk::ProtoChunk;
        use crate::world::{BlockAccessor, WorldPortalExt};
        use rocketmc_data::{
            Block, BlockState, block_properties::SculkShriekerLikeProperties, dimension::Dimension,
            placed_feature::PlacedFeature as PlacedFeatureKey,
        };
        use rocketmc_util::world_seed::Seed;

        struct DummyPortalExt;
        impl WorldPortalExt for DummyPortalExt {
            fn can_place_at(
                &self,
                _block: &Block,
                _state: &BlockState,
                _block_accessor: &dyn BlockAccessor,
                _block_pos: &BlockPos,
            ) -> bool {
                true
            }
            fn mirror(
                &self,
                _block: &Block,
                state_id: rocketmc_data::BlockStateId,
                mirror: rocketmc_data::Mirror,
            ) -> &'static BlockState {
                BlockState::from_id(state_id).mirror(mirror)
            }
            fn rotate(
                &self,
                _block: &Block,
                state_id: rocketmc_data::BlockStateId,
                rotation: rocketmc_data::Rotation,
            ) -> &'static BlockState {
                BlockState::from_id(state_id).rotate(rotation)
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

        let placed = PLACED_FEATURES
            .get(&PlacedFeatureKey::SculkPatchAncientCity)
            .expect("ancient city placed feature");
        let world_gen = get_world_gen(
            Seed(7),
            Dimension::OVERWORLD,
            false,
            Vec::new(),
            String::new(),
        );

        let mut shriekers = 0;
        let mut summoning = 0;
        let mut sculk = 0;
        for attempt in 0..40 {
            let mut chunk = ProtoChunk::new(0, 0, &world_gen);
            // A flat cave: stone below y=-30, air above.
            for x in 0..16 {
                for z in 0..16 {
                    for y in -64..-30 {
                        chunk.set_block_state(x, y, z, Block::STONE.default_state);
                    }
                    for y in -30..-10 {
                        chunk.set_block_state(x, y, z, Block::AIR.default_state);
                    }
                }
            }
            let mut random = RandomGenerator::Xoroshiro(Xoroshiro::from_seed(attempt));
            placed.generate_in_proto_chunk(
                &mut chunk,
                &DummyPortalExt,
                PlacedFeatureKey::SculkPatchAncientCity,
                &mut random,
                BlockPos::new(8, -30, 8),
            );
            for x in 0..16 {
                for z in 0..16 {
                    for y in -64..-10 {
                        let id = chunk
                            .get_block_state(&rocketmc_util::math::vector3::Vector3::new(x, y, z));
                        let block = id.to_block_id();
                        if block == rocketmc_data::BlockId::SCULK {
                            sculk += 1;
                        }
                        if block == rocketmc_data::BlockId::SCULK_SHRIEKER {
                            shriekers += 1;
                            if SculkShriekerLikeProperties::from_state_id(id).can_summon {
                                summoning += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(sculk > 0, "the sculk patch itself placed nothing");
        assert!(
            shriekers > 0,
            "no shriekers were placed by the ancient city feature (sculk={sculk})"
        );
        assert_eq!(
            shriekers, summoning,
            "every ancient city shrieker must have can_summon=true"
        );
    }

    #[test]
    fn bonemeal_feature_tag_resolves_to_placeable_blocks() {
        assert_eq!(BONE_MEAL_FEATURES.len(), 8);
        let mut random = RandomGenerator::Xoroshiro(Xoroshiro::from_seed(0));
        for key in BONE_MEAL_FEATURES.iter() {
            let Some(ConfiguredFeature::SimpleBlock(feature)) = CONFIGURED_FEATURES.get(key) else {
                panic!("bonemeal feature {key:?} must place a block");
            };
            assert!(
                feature
                    .to_place
                    .get_for_bonemeal(&mut random, BlockPos::new(0, 64, 0))
                    .is_some()
            );
        }
    }

    #[test]
    fn bonemeal_features_use_tag_output() {
        let tag_values = rocketmc_data::tag::get_tag_values(
            rocketmc_data::tag::RegistryKey::WorldgenConfiguredFeature,
            "minecraft:can_spawn_from_bone_meal",
        );
        assert!(tag_values.is_some());
        let values = tag_values.unwrap();
        assert_eq!(values.len(), 8);
        assert!(values.contains(&"flower_default"));
        assert!(values.contains(&"wildflower"));
    }
}
