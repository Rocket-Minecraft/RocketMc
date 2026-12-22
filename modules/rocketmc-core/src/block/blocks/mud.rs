use rocketmc_macros::rocketmc_block;

use crate::block::{BlockBehaviour, PathComputationType};

#[rocketmc_block("minecraft:mud")]
pub struct MudBlock;

impl BlockBehaviour for MudBlock {
    fn is_pathfindable(
        &self,
        _state: &rocketmc_data::BlockState,
        _computation_type: PathComputationType,
    ) -> bool {
        false
    }
}
