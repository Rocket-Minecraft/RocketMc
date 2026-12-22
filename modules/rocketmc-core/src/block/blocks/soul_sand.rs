use rocketmc_macros::rocketmc_block;

use crate::block::{BlockBehaviour, PathComputationType};

#[rocketmc_block("minecraft:soul_sand")]
pub struct SoulSandBlock;

impl BlockBehaviour for SoulSandBlock {
    fn is_pathfindable(
        &self,
        _state: &rocketmc_data::BlockState,
        _computation_type: PathComputationType,
    ) -> bool {
        false
    }
}
