use rocketmc_macros::rocketmc_block;

use rocketmc_data::sound::Sound;
use rocketmc_util::math::vector3::Vector3;

use crate::block::{
    BlockBehaviour, OnEntityCollisionArgs, OnLandedUponArgs, PathComputationType,
    UpdateEntityMovementAfterFallOnArgs, stop_vertical_movement_after_fall,
};

#[rocketmc_block("minecraft:honey_block")]
pub struct HoneyBlock;

impl BlockBehaviour for HoneyBlock {
    /// Vanilla `HoneyBlock.entityInside`: entities falling alongside the block slide down it.
    fn on_entity_collision(&self, args: OnEntityCollisionArgs<'_>) {
        let entity = args.entity.get_entity();
        // Vanilla reads the entity's known movement: for a player that is the
        // client's own motion (`Entity.movement`); `Entity.velocity` stays server
        // owned and is ~0 for players, so sliding never registered and the
        // fall distance was never reset.
        let velocity = entity.known_movement();
        let position = entity.pos.load();
        let bounds = entity.bounding_box.load();
        let half_width = (bounds.max.x - bounds.min.x) / 2.0;
        let dx = (f64::from(args.position.0.x) + 0.5 - position.x).abs();
        let dz = (f64::from(args.position.0.z) + 0.5 - position.z).abs();
        let reach = 0.4375 + half_width;

        let sliding = !entity.on_ground.load(std::sync::atomic::Ordering::Relaxed)
            && position.y <= f64::from(args.position.0.y) + 0.9375 - 1.0e-7
            && velocity.y < -0.08
            && (dx + 1.0e-7 > reach || dz + 1.0e-7 > reach);
        if !sliding {
            return;
        }

        // Vanilla `maybeDoSlideAchievement`: once a second for players.
        if let Some(player) = args.entity.get_player()
            && player
                .tick_counter
                .load(std::sync::atomic::Ordering::Relaxed)
                % 20
                == 0
        {
            player.trigger_advancement(
                crate::entity::player::advancement::trigger::AdvancementTrigger::SlideDownBlock {
                    block_id: "minecraft:honey_block".to_string(),
                },
            );
        }

        // Vanilla `doSlideMovement`: sink slowly and keep the horizontal direction.
        let slid = if velocity.y < -0.13 {
            let scale = -0.05 / velocity.y;
            Vector3::new(velocity.x * scale, -0.05, velocity.z * scale)
        } else {
            Vector3::new(velocity.x, -0.05, velocity.z)
        };
        // Vanilla `resetFallDistance`.
        if let Some(living) = args.entity.get_living_entity() {
            living.fall_distance.store(0.0);
        }
        // Players slide client-side; sending the server's copy back would fight
        // the client's prediction.
        if args.entity.get_player().is_none() {
            entity.velocity.store(slid);
            entity.send_velocity();
        }

        if rand::random::<u8>().is_multiple_of(5) {
            entity.play_sound(Sound::BlockHoneyBlockSlide);
        }
    }

    fn on_landed_upon(&self, args: OnLandedUponArgs<'_>) {
        if let Some(living) = args.entity.get_living_entity() {
            living.handle_fall_damage(args.entity, args.fall_distance, 0.2);
        }
    }

    fn update_entity_movement_after_fall_on(&self, args: UpdateEntityMovementAfterFallOnArgs<'_>) {
        stop_vertical_movement_after_fall(args.entity);
    }

    fn is_pathfindable(
        &self,
        _state: &rocketmc_data::BlockState,
        _computation_type: PathComputationType,
    ) -> bool {
        false
    }
}
