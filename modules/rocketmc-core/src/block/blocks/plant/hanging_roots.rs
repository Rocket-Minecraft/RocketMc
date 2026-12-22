use rocketmc_data::block_properties::MangroveRootsLikeProperties as HangingRootsLikeProperties;
use rocketmc_data::fluid::Fluid;
use rocketmc_data::{Block, BlockDirection, BlockStateId};
use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockAccessor;

use crate::block::{BlockBehaviour, CanPlaceAtArgs, GetStateForNeighborUpdateArgs, OnPlaceArgs};

#[rocketmc_block("minecraft:hanging_roots")]
pub struct HangingRootsBlock;

impl HangingRootsBlock {
    #[must_use]
    pub fn can_survive(world: &dyn BlockAccessor, pos: &BlockPos) -> bool {
        let above_pos = pos.up();
        let above_state = world.get_block_state(&above_pos);
        above_state.is_side_solid(BlockDirection::Down)
    }
}

impl BlockBehaviour for HangingRootsBlock {
    fn can_place_at(&self, args: CanPlaceAtArgs<'_>) -> bool {
        Self::can_survive(args.block_accessor, args.position)
    }

    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut props = HangingRootsLikeProperties::default(args.block);
        props.waterlogged = args.replacing.water_source();
        props.to_state_id(args.block)
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        if args.direction == BlockDirection::Up && !Self::can_survive(args.world, args.position) {
            return Block::AIR.default_state.id;
        }

        let props = HangingRootsLikeProperties::from_state_id(args.state_id);
        if props.waterlogged {
            args.world.schedule_fluid_tick(
                &Fluid::WATER,
                *args.position,
                Fluid::WATER.flow_speed as u16,
                TickPriority::Normal,
            );
        }

        args.state_id
    }
}
