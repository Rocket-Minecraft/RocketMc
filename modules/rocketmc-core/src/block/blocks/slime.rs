use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::vector3::Vector3;

use crate::block::{
    BlockBehaviour, OnEntityStepArgs, OnLandedUponArgs, UpdateEntityMovementAfterFallOnArgs,
    bounce_entity_after_fall,
};

#[rocketmc_block("minecraft:slime_block")]
pub struct SlimeBlock;

impl BlockBehaviour for SlimeBlock {
    fn on_landed_upon(&self, args: OnLandedUponArgs<'_>) {
        // Vanilla `SlimeBlock.onLandedUpon`: an entity suppressing the bounce
        // (i.e. sneaking) takes the full fall damage, while everything else
        // lands softly with no damage at all.
        if let Some(living) = args.entity.get_living_entity() {
            let damage_modifier = if args.entity.get_entity().is_sneaking() {
                1.0
            } else {
                0.0
            };
            living.handle_fall_damage(args.entity, args.fall_distance, damage_modifier);
        }
    }

    fn update_entity_movement_after_fall_on(&self, args: UpdateEntityMovementAfterFallOnArgs<'_>) {
        bounce_entity_after_fall(args.entity, 1.0);
    }

    fn on_entity_step(&self, args: OnEntityStepArgs<'_>) {
        let entity = args.entity.get_entity();
        let velocity = entity.velocity.load();
        let abs_y = velocity.y.abs();
        if abs_y < 0.1 && !args.entity.is_stepping_carefully() {
            let scale = 0.4 + abs_y * 0.2;
            entity.velocity.store(Vector3::new(
                velocity.x * scale,
                velocity.y,
                velocity.z * scale,
            ));
        }
    }
}
