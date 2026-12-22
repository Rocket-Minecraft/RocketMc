use rocketmc_macros::rocketmc_block;

use crate::block::BlockBehaviour;

#[rocketmc_block("minecraft:tinted_glass")]
pub struct TintedGlassBlock;

impl BlockBehaviour for TintedGlassBlock {}
