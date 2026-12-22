use crate::block::GetStateForNeighborUpdateArgs;
use crate::block::{BlockBehaviour, BlockMetadata, BonemealArgs, CanPlaceAtArgs};
use rocketmc_data::BlockStateId;
use rocketmc_data::configured_feature::ConfiguredFeature as FeatureKey;
use rocketmc_data::placed_feature::PlacedFeature;
use rocketmc_data::tag::Taggable;
use rocketmc_data::{Block, BlockId, tag};
use rocketmc_util::random::{RandomGenerator, xoroshiro128::Xoroshiro};
use rocketmc_world::generation::feature::configured_features::CONFIGURED_FEATURES;
use rocketmc_world::generation::height_limit::HeightLimitView;

use crate::world::generation_cache::WorldGenerationCache;

pub struct FungusBlock;

impl BlockMetadata for FungusBlock {
    fn ids() -> Box<[BlockId]> {
        [BlockId::CRIMSON_FUNGUS, BlockId::WARPED_FUNGUS].into()
    }
}

impl BlockBehaviour for FungusBlock {
    fn can_place_at(&self, args: CanPlaceAtArgs<'_>) -> bool {
        let block_below = args.block_accessor.get_block(&args.position.down());
        if args.block == &Block::WARPED_FUNGUS {
            block_below.has_tag(&tag::Block::MINECRAFT_SUPPORTS_WARPED_FUNGUS)
        } else {
            block_below.has_tag(&tag::Block::MINECRAFT_SUPPORTS_CRIMSON_FUNGUS)
        }
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        let block_below = args.world.get_block(&args.position.down());
        let can_survive = if args.block == &Block::WARPED_FUNGUS {
            block_below.has_tag(&tag::Block::MINECRAFT_SUPPORTS_WARPED_FUNGUS)
        } else {
            block_below.has_tag(&tag::Block::MINECRAFT_SUPPORTS_CRIMSON_FUNGUS)
        };
        if !can_survive {
            return Block::AIR.default_state.id;
        }
        args.state_id
    }

    fn is_valid_bonemeal_target(&self, args: BonemealArgs<'_>) -> bool {
        // Vanilla `NetherFungusBlock.isValidBonemealTarget`: the block below
        // must be the matching nylium and the block above the fungus must be
        // inside the build height.
        let required_base = if args.block == &Block::WARPED_FUNGUS {
            &Block::WARPED_NYLIUM
        } else {
            &Block::CRIMSON_NYLIUM
        };
        args.world.get_block(&args.position.down()) == required_base
            && args.world.is_in_build_limit(args.position.up())
    }

    fn is_bonemeal_success(&self, _args: BonemealArgs<'_>) -> bool {
        // Vanilla `NetherFungusBlock.isBonemealSuccess`: nextFloat() < 0.4.
        rand::random::<f32>() < 0.4
    }

    fn perform_bonemeal(&self, args: BonemealArgs<'_>) {
        // Vanilla `NetherFungusBlock.performBonemeal`: place the planted
        // giant-fungus feature (`crimson_fungus_planted` /
        // `warped_fungus_planted`) at the fungus position.
        let (key, placed) = if args.block == &Block::WARPED_FUNGUS {
            (FeatureKey::WarpedFungusPlanted, PlacedFeature::WarpedFungi)
        } else {
            (
                FeatureKey::CrimsonFungusPlanted,
                PlacedFeature::CrimsonFungi,
            )
        };
        let Some(feature) = CONFIGURED_FEATURES.get(&key) else {
            return;
        };
        let portal = args.world.level.world_portal.load_full();
        let Some(portal) = portal.as_ref() else {
            return;
        };
        let mut cache = WorldGenerationCache::new(args.world.clone(), args.position);
        let mut random = RandomGenerator::Xoroshiro(Xoroshiro::from_seed(rand::random()));
        let (min_y, height) = (cache.bottom_y(), cache.height());
        feature.generate(
            &mut cache,
            &**portal,
            min_y,
            height,
            placed,
            &mut random,
            *args.position,
        );
        cache.apply();
    }
}
