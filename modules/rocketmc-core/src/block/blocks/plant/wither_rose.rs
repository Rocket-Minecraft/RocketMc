use crate::block::{GetStateForNeighborUpdateArgs, blocks::plant::PlantBlockBase};
use rocketmc_data::BlockStateId;
use rocketmc_data::{
    damage::DamageType,
    effect::StatusEffect,
    tag::{self, Taggable},
};
use rocketmc_macros::rocketmc_block;
use rocketmc_util::Difficulty;

use crate::block::{BlockBehaviour, CanPlaceAtArgs, OnEntityCollisionArgs};
#[rocketmc_block("minecraft:wither_rose")]
pub struct WitherRoseBlock;

impl BlockBehaviour for WitherRoseBlock {
    fn on_entity_collision(&self, args: OnEntityCollisionArgs<'_>) {
        // Vanilla `WitherRoseBlock.entityInside` (verified against the 26.3
        // decompile): the wither effect is applied to *any* living entity that
        // is not invulnerable to wither damage, on non-peaceful difficulty.
        // There is no undead/wither-skeleton exemption, and no direct damage -
        // the block only applies the effect for 40 ticks.
        if let Some(living_entity) = args.entity.get_living_entity() {
            if args.world.level_info.load().difficulty == Difficulty::Peaceful {
                return;
            }
            if !living_entity
                .entity
                .is_invulnerable_to(&DamageType::WITHER, None)
            {
                let effect = rocketmc_data::potion::Effect {
                    effect_type: &StatusEffect::WITHER,
                    duration: 40,
                    amplifier: 0,
                    ambient: false,
                    show_particles: true,
                    show_icon: true,
                    blend: true,
                };
                living_entity.add_effect(effect);
            }
        }
    }
    fn can_place_at(&self, args: CanPlaceAtArgs<'_>) -> bool {
        <Self as PlantBlockBase>::can_place_at(self, args.block_accessor, args.position)
    }
    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        <Self as PlantBlockBase>::get_state_for_neighbor_update(
            self,
            args.world,
            args.position,
            args.state_id,
        )
    }
}

impl PlantBlockBase for WitherRoseBlock {
    fn can_plant_on_top(
        &self,
        block_accessor: &dyn rocketmc_world::world::BlockAccessor,
        pos: &rocketmc_util::math::position::BlockPos,
    ) -> bool {
        let support_block = block_accessor.get_block(pos);
        support_block.has_tag(&tag::Block::MINECRAFT_SUPPORTS_WITHER_ROSE)
    }
}
