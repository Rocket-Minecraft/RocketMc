use rocketmc_data::Block;
use rocketmc_data::BlockDirection;
use rocketmc_data::block_properties::TargetProperties;
use rocketmc_data::entity::EntityType;
use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockFlags;

use crate::block::{
    BlockBehaviour, EmitsRedstonePowerArgs, GetRedstonePowerArgs, OnProjectileHitArgs,
    OnScheduledTickArgs, PlacedArgs,
};

fn get_redstone_strength(hit_pos: &Vector3<f64>, hit_face: BlockDirection) -> u8 {
    let dist_x = ((hit_pos.x - hit_pos.x.floor()) - 0.5).abs();
    let dist_y = ((hit_pos.y - hit_pos.y.floor()) - 0.5).abs();
    let dist_z = ((hit_pos.z - hit_pos.z.floor()) - 0.5).abs();

    // Vanilla `TargetBlock.getRedstoneStrength`: the distance is measured across
    // the face - the two axes *perpendicular* to the hit face's axis (the axis
    // of the hit face itself is excluded).
    let distance = match hit_face {
        // Y axis: max(distX, distZ)
        BlockDirection::Up | BlockDirection::Down => dist_x.max(dist_z),
        // Z axis: max(distX, distY)
        BlockDirection::North | BlockDirection::South => dist_x.max(dist_y),
        // X axis: max(distY, distZ)
        BlockDirection::East | BlockDirection::West => dist_y.max(dist_z),
    };

    let norm = ((0.5 - distance) / 0.5).clamp(0.0, 1.0);
    let power = (15.0 * norm).ceil() as u8;
    power.max(1)
}

#[rocketmc_block("minecraft:target")]
pub struct TargetBlock;

impl BlockBehaviour for TargetBlock {
    fn emits_redstone_power(&self, _args: EmitsRedstonePowerArgs<'_>) -> bool {
        true
    }

    fn get_weak_redstone_power(&self, args: GetRedstonePowerArgs<'_>) -> u8 {
        let props = TargetProperties::from_state_id(args.state.id);
        props.r#power
    }

    fn on_projectile_hit(&self, args: OnProjectileHitArgs<'_>) {
        // Vanilla `TargetBlock.onProjectileHit`: the strength is always
        // computed, the block output only updated when no tick is scheduled,
        // and `minecraft:target_hit` fires for the owning player with the
        // computed strength and the projectile.
        let redstone_strength = get_redstone_strength(args.hit_pos, args.hit_face);
        if let Some(player) = args
            .projectile
            .get_projectile_owner()
            .and_then(|owner| owner.get_player(args.world))
        {
            player.increment_stat(
                rocketmc_data::statistic::StatisticCategory::Custom,
                rocketmc_data::statistic::CustomStatistic::TargetHit as i32,
                1,
            );
            // Vanilla `TargetBlockTrigger`: the `projectile` entity predicate
            // is evaluated against a loot context whose `this` is the
            // projectile, so its distance conditions are measured between
            // the projectile and the player.
            let projectile_pos = args.projectile.get_entity().pos.load();
            let player_pos = player.position();
            let distance = (projectile_pos.x - player_pos.x).hypot(projectile_pos.z - player_pos.z);
            player.trigger_advancement(
                crate::entity::player::advancement::trigger::AdvancementTrigger::Bullseye {
                    signal_strength: i32::from(redstone_strength),
                    distance,
                },
            );
        }
        if !args
            .world
            .is_block_tick_scheduled(args.position, args.block)
        {
            let power = redstone_strength;
            let mut props = TargetProperties::from_state_id(args.state.id);
            props.r#power = power;
            args.world.set_block_state(
                args.position,
                props.to_state_id(args.block),
                BlockFlags::NOTIFY_ALL,
            );
            let entity_type = args.projectile.get_entity().entity_type;
            let delay = if entity_type == &EntityType::ARROW
                || entity_type == &EntityType::SPECTRAL_ARROW
                || entity_type == &EntityType::TRIDENT
            {
                20
            } else {
                8
            };
            args.world
                .schedule_block_tick(args.block, *args.position, delay, TickPriority::Normal);
        }
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        let state_id = args.world.get_block_state_id(args.position);
        let mut props = TargetProperties::from_state_id(state_id);
        if props.r#power != 0 {
            props.r#power = 0;
            args.world.set_block_state(
                args.position,
                props.to_state_id(args.block),
                BlockFlags::NOTIFY_ALL,
            );
        }
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        if Block::from_state_id(args.old_state_id) != args.block {
            let mut props = TargetProperties::from_state_id(args.state_id);
            if props.r#power != 0
                && !args
                    .world
                    .is_block_tick_scheduled(args.position, args.block)
            {
                props.r#power = 0;
                args.world.set_block_state(
                    args.position,
                    props.to_state_id(args.block),
                    BlockFlags::NOTIFY_LISTENERS | BlockFlags::FORCE_STATE,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_redstone_strength_matches_vanilla_formula() {
        // A hit on a vertical (west) face excludes the X axis: distance is
        // `max(distY, distZ)` (vanilla `TargetBlock.getRedstoneStrength`).
        // Center hit gives power 15
        assert_eq!(
            get_redstone_strength(&Vector3::new(0.0, 0.5, 0.5), BlockDirection::West),
            15
        );
        // Distance 0.1 from center gives power 12
        assert_eq!(
            get_redstone_strength(&Vector3::new(0.0, 0.4, 0.5), BlockDirection::West),
            12
        );
        // Distance 0.25 from center gives power 8
        assert_eq!(
            get_redstone_strength(&Vector3::new(0.0, 0.25, 0.5), BlockDirection::West),
            8
        );
        // Distance 0.45 from center gives power 2
        assert_eq!(
            get_redstone_strength(&Vector3::new(0.0, 0.05, 0.5), BlockDirection::West),
            2
        );
        // Edge hit gives minimum power 1
        assert_eq!(
            get_redstone_strength(&Vector3::new(0.0, 0.0, 0.5), BlockDirection::West),
            1
        );
        // A hit on the top face excludes the Y axis: distance is `max(distX, distZ)`.
        // 0.25 off-center on both horizontal axes -> power 8
        assert_eq!(
            get_redstone_strength(&Vector3::new(0.25, 1.0, 0.25), BlockDirection::Up),
            8
        );
        // The same position hit on a west face excludes the X axis instead:
        // distance = max(distY, distZ) = 0.5 -> minimum power, showing that the
        // hit face's axis choice matters.
        assert_eq!(
            get_redstone_strength(&Vector3::new(0.25, 1.0, 0.25), BlockDirection::West),
            1
        );
    }
}
