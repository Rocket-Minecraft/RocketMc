use rocketmc_macros::rocketmc_block;

use crate::block::BlockBehaviour;

#[rocketmc_block("minecraft:structure_void")]
pub struct StructureVoidBlock;

impl BlockBehaviour for StructureVoidBlock {}
