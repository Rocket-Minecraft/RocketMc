use rocketmc_util::{math::position::BlockPos, random::RandomGenerator};

use crate::{
    generation::{feature::placed_features::PlacedFeatureWrapper, proto_chunk::GenerationCache},
    world::WorldPortalExt,
};

/// Runs its placed features one after another at the same origin, in list order, and stops at the
/// first one that fails (unlike `OverlayFeature`, which runs all of them).
pub struct SequenceFeature {
    pub features: Vec<PlacedFeatureWrapper>,
}

impl SequenceFeature {
    /// Returns `true` only if every child placed something; later children are skipped after a failure.
    #[expect(clippy::too_many_arguments)]
    pub fn generate<T: GenerationCache>(
        &self,
        chunk: &mut T,
        block_registry: &dyn WorldPortalExt,
        min_y: i8,
        height: u16,
        feature_name: rocketmc_data::placed_feature::PlacedFeature,
        random: &mut RandomGenerator,
        origin: BlockPos,
    ) -> bool {
        for wrapper in &self.features {
            let Some(placed_feature) = wrapper.get() else {
                return false;
            };
            let target_feature_name = match wrapper {
                PlacedFeatureWrapper::Named(name) => *name,
                PlacedFeatureWrapper::Direct(_) => feature_name,
            };
            if !placed_feature.generate(
                chunk,
                block_registry,
                min_y,
                height,
                target_feature_name,
                random,
                origin,
            ) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use rocketmc_data::{Block, BlockState, Mirror, Rotation, dimension::Dimension};
    use rocketmc_util::{
        math::{int_provider::IntProvider, position::BlockPos, vector3::Vector3},
        random::{RandomGenerator, legacy_rand::LegacyRand},
        world_seed::Seed,
    };

    use super::SequenceFeature;
    use crate::{
        generation::{
            block_state_provider::{BlockStateProvider, SimpleStateProvider},
            feature::{
                configured_features::ConfiguredFeature,
                features::simple_block::SimpleBlockFeature,
                placed_features::{
                    Feature, OffsetPlacementModifier, PlacedFeature, PlacedFeatureWrapper,
                    PlacementModifier,
                },
            },
            generator::{GeneratorInit, VanillaGenerator, WorldGenerator},
            proto_chunk::{GenerationCache, ProtoChunk},
        },
        world::{BlockAccessor, WorldPortalExt},
    };

    struct AlwaysPlaceable;

    impl WorldPortalExt for AlwaysPlaceable {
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
            mirror: Mirror,
        ) -> &'static BlockState {
            BlockState::from_id(state_id).mirror(mirror)
        }

        fn rotate(
            &self,
            _block: &Block,
            state_id: rocketmc_data::BlockStateId,
            rotation: Rotation,
        ) -> &'static BlockState {
            BlockState::from_id(state_id).rotate(rotation)
        }

        fn spawn_mobs_for_chunk_generation(
            &self,
            _cache: &mut dyn GenerationCache,
            _biome: &'static rocketmc_data::biome::Biome,
            _chunk_x: i32,
            _chunk_z: i32,
        ) {
        }
    }

    fn simple_block(block: &Block, y_offset: i32) -> PlacedFeatureWrapper {
        let placement = if y_offset == 0 {
            Vec::new()
        } else {
            vec![PlacementModifier::Offset(OffsetPlacementModifier {
                x: IntProvider::Constant(0),
                y: IntProvider::Constant(y_offset),
                z: IntProvider::Constant(0),
            })]
        };
        PlacedFeatureWrapper::Direct(PlacedFeature {
            feature: Feature::Inlined(Box::new(ConfiguredFeature::SimpleBlock(
                SimpleBlockFeature {
                    to_place: BlockStateProvider::Simple(SimpleStateProvider {
                        state: block.default_state,
                    }),
                    schedule_tick: None,
                },
            ))),
            placement,
        })
    }

    fn test_chunk() -> ProtoChunk {
        let world_gen = WorldGenerator::Noise(Box::new(VanillaGenerator::new(
            Seed(42),
            Dimension::OVERWORLD,
        )));
        ProtoChunk::new(0, 0, &world_gen)
    }

    fn failing_child() -> PlacedFeatureWrapper {
        PlacedFeatureWrapper::Direct(PlacedFeature {
            feature: Feature::Inlined(Box::new(ConfiguredFeature::NoOp)),
            placement: Vec::new(),
        })
    }

    fn run(sequence: &SequenceFeature, chunk: &mut ProtoChunk) -> bool {
        let mut random = RandomGenerator::Legacy(LegacyRand::from_seed(42));
        sequence.generate(
            chunk,
            &AlwaysPlaceable,
            -64,
            384,
            rocketmc_data::placed_feature::PlacedFeature::DesertWell,
            &mut random,
            BlockPos::new(8, 70, 8),
        )
    }

    fn is_block(chunk: &ProtoChunk, y: i32, block: &Block) -> bool {
        GenerationCache::get_block_state(chunk, &Vector3::new(8, y, 8)).to_block_id() == block.id
    }

    #[test]
    fn children_run_in_order_at_the_same_origin() {
        let mut chunk = test_chunk();
        // Stone then cobblestone on the same block: only in-order execution leaves cobblestone.
        let sequence = SequenceFeature {
            features: vec![
                simple_block(&Block::STONE, 0),
                simple_block(&Block::DIRT, 1),
                simple_block(&Block::COBBLESTONE, 0),
            ],
        };

        assert!(run(&sequence, &mut chunk));
        assert!(is_block(&chunk, 70, &Block::COBBLESTONE));
        assert!(is_block(&chunk, 71, &Block::DIRT));
    }

    #[test]
    fn failing_first_child_skips_the_rest() {
        let mut chunk = test_chunk();
        let sequence = SequenceFeature {
            features: vec![failing_child(), simple_block(&Block::STONE, 0)],
        };

        assert!(!run(&sequence, &mut chunk));
        assert!(is_block(&chunk, 70, &Block::AIR));
    }

    #[test]
    fn earlier_children_stay_placed_when_a_later_child_fails() {
        let mut chunk = test_chunk();
        let sequence = SequenceFeature {
            features: vec![
                simple_block(&Block::STONE, 0),
                failing_child(),
                simple_block(&Block::DIRT, 1),
            ],
        };

        assert!(!run(&sequence, &mut chunk));
        assert!(is_block(&chunk, 70, &Block::STONE));
        assert!(is_block(&chunk, 71, &Block::AIR));
    }
}
