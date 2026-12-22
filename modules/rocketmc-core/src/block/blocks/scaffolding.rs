use rocketmc_data::block_properties::ScaffoldingLikeProperties;
use rocketmc_data::fluid::Fluid;
use rocketmc_data::{Block, BlockDirection, BlockStateId};
use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::{BlockAccessor, BlockFlags};

use crate::block::{
    BlockBehaviour, CanPlaceAtArgs, GetStateForNeighborUpdateArgs, OnPlaceArgs,
    OnScheduledTickArgs, PlacedArgs,
};
use crate::entity::falling::FallingEntity;

#[rocketmc_block("minecraft:scaffolding")]
pub struct ScaffoldingBlock;

impl ScaffoldingBlock {
    #[must_use]
    pub fn get_distance(world: &dyn BlockAccessor, pos: &BlockPos) -> u8 {
        // Vanilla `ScaffoldingBlock.getDistance`: scaffolding below provides its
        // own distance as the starting value (not an early return), and the
        // horizontal neighbours are still scanned and can lower it via
        // `min(distance, neighbour.distance + 1)` with an early-out at 1.
        let below_pos = pos.down();
        let (below_block, below_state) = world.get_block_and_state(&below_pos);
        let mut distance = 7u8;
        if below_block == &Block::SCAFFOLDING {
            distance = ScaffoldingLikeProperties::from_state_id(below_state.id).distance;
        } else if below_state.is_side_solid(BlockDirection::Up) {
            return 0;
        }

        for dir in BlockDirection::horizontal() {
            let neighbor_pos = pos.offset(dir.to_offset());
            let (neighbor_block, neighbor_state) = world.get_block_and_state(&neighbor_pos);
            if neighbor_block == &Block::SCAFFOLDING {
                let dist = ScaffoldingLikeProperties::from_state_id(neighbor_state.id).distance;
                distance = distance.min(dist.saturating_add(1));
                if distance == 1 {
                    break;
                }
            }
        }
        distance.min(7)
    }

    #[must_use]
    pub fn is_bottom(world: &dyn BlockAccessor, pos: &BlockPos, distance: u8) -> bool {
        distance > 0 && world.get_block(&pos.down()) != &Block::SCAFFOLDING
    }
}

impl BlockBehaviour for ScaffoldingBlock {
    fn can_place_at(&self, args: CanPlaceAtArgs<'_>) -> bool {
        Self::get_distance(args.block_accessor, args.position) < 7
    }

    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let distance = Self::get_distance(args.world, args.position);
        let mut props = ScaffoldingLikeProperties::default(args.block);
        props.distance = distance;
        props.bottom = Self::is_bottom(args.world, args.position, distance);
        props.waterlogged = args.replacing.water_source();
        props.to_state_id(args.block)
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        args.world
            .schedule_block_tick(args.block, *args.position, 1, TickPriority::Normal);
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        let props = ScaffoldingLikeProperties::from_state_id(args.state_id);
        if props.waterlogged {
            args.world.schedule_fluid_tick(
                &Fluid::WATER,
                *args.position,
                Fluid::WATER.flow_speed as u16,
                TickPriority::Normal,
            );
        }
        args.world
            .schedule_block_tick(args.block, *args.position, 1, TickPriority::Normal);
        args.state_id
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        let state = args.world.get_block_state(args.position);
        let props = ScaffoldingLikeProperties::from_state_id(state.id);
        let distance = Self::get_distance(args.world.as_ref(), args.position);
        let mut new_props = props;
        new_props.distance = distance;
        new_props.bottom = Self::is_bottom(args.world.as_ref(), args.position, distance);
        let new_state_id = new_props.to_state_id(args.block);

        if new_props.distance == 7 {
            if props.distance == 7 {
                FallingEntity::replace_spawn(args.world, *args.position, new_state_id);
            } else {
                args.world
                    .break_block(args.position, None, BlockFlags::NOTIFY_ALL);
            }
        } else if state.id != new_state_id {
            args.world
                .set_block_state(args.position, new_state_id, BlockFlags::NOTIFY_ALL);
        }
    }
}
