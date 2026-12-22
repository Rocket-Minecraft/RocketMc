use std::sync::Arc;

use crate::block::{
    BlockBehaviour, CanPlaceAtArgs, GetStateForNeighborUpdateArgs, OnLandedUponArgs, OnPlaceArgs,
    OnScheduledTickArgs, PathComputationType, RandomTickArgs,
};
use crate::world::World;
use rand::RngExt;
use rocketmc_data::block_properties::FarmlandLikeProperties;
use rocketmc_data::tag;
use rocketmc_data::tag::Taggable;
use rocketmc_data::{Block, BlockDirection, BlockState, BlockStateId};
use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockAccessor;
use rocketmc_world::world::BlockFlags;

type FarmlandProperties = FarmlandLikeProperties;

/// Vanilla `Block.pushEntitiesUp`: before a block is replaced by a taller one, entities that
/// overlap the newly occupied volume are lifted onto its top face.
///
/// This handles the stacked-slab case vanilla relies on here (farmland/dirt path to dirt): the
/// new volume is the part of each new collision box above the old boxes that cover it.
pub(crate) fn push_entities_up(
    world: &Arc<World>,
    pos: &BlockPos,
    old_state: &BlockState,
    new_state: &BlockState,
) {
    let old_boxes: Vec<_> = old_state
        .get_block_collision_shapes_at(pos)
        .map(|shape| shape.at_pos(*pos))
        .collect();

    for new_box in new_state
        .get_block_collision_shapes_at(pos)
        .map(|shape| shape.at_pos(*pos))
    {
        let mut region = new_box;
        for old_box in &old_boxes {
            let covers_footprint = old_box.min.x <= new_box.min.x
                && old_box.max.x >= new_box.max.x
                && old_box.min.z <= new_box.min.z
                && old_box.max.z >= new_box.max.z;
            if covers_footprint {
                region.min.y = region.min.y.max(old_box.max.y);
            }
        }
        if region.max.y <= region.min.y {
            continue;
        }

        for entity in world.get_entities_at_box(&region) {
            let base = entity.get_entity();
            let entity_box = base.bounding_box.load();
            let lift = region.max.y - entity_box.min.y;
            if lift <= 0.0 || lift > 1.0 {
                continue;
            }
            let position = base.pos.load();
            entity.teleport(
                Vector3::new(position.x, position.y + lift, position.z),
                None,
                None,
                world.clone(),
            );
        }
    }
}

/// Vanilla `FarmBlock.turnToDirt`: lifts overlapping entities, then places dirt.
pub(crate) fn turn_to_dirt(world: &Arc<World>, pos: &BlockPos) {
    let old_state = world.get_block_state(pos);
    push_entities_up(world, pos, old_state, Block::DIRT.default_state);
    world.set_block_state(pos, Block::DIRT.default_state.id, BlockFlags::NOTIFY_ALL);
}

#[rocketmc_block("minecraft:farmland")]
pub struct FarmlandBlock;

impl BlockBehaviour for FarmlandBlock {
    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        if !can_place_at(args.world.as_ref(), args.position) {
            turn_to_dirt(args.world, args.position);
        }
    }

    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        if !can_place_at(args.world, args.position) {
            return Block::DIRT.default_state.id;
        }
        args.block.default_state.id
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        if args.direction == BlockDirection::Up && !can_place_at(args.world, args.position) {
            args.world
                .schedule_block_tick(args.block, *args.position, 1, TickPriority::Normal);
        }
        args.state_id
    }

    fn can_place_at(&self, args: CanPlaceAtArgs<'_>) -> bool {
        can_place_at(args.block_accessor, args.position)
    }

    fn on_landed_upon(&self, args: OnLandedUponArgs<'_>) {
        if let Some(living) = args.entity.get_living_entity() {
            let entity = args.entity.get_entity();
            let pos = entity.get_supporting_block_pos().unwrap_or_else(|| {
                let entity_pos = entity.pos.load();
                BlockPos(Vector3::new(
                    entity_pos.x.floor() as i32,
                    (entity_pos.y - 0.2).floor() as i32,
                    entity_pos.z.floor() as i32,
                ))
            });
            if args.world.get_block(&pos) == &Block::FARMLAND
                && rand::rng().random::<f32>() < args.fall_distance - 0.5
            {
                let can_trample = args.entity.get_player().map_or_else(
                    || args.world.level_info.load().game_rules.mob_griefing,
                    |player| !args.world.is_in_spawn_protection(player, &pos),
                );
                let dim = entity.entity_dimension.load();
                if can_trample && dim.width * dim.width * dim.height > 0.512 {
                    turn_to_dirt(args.world, &pos);
                }
            }
            living.handle_fall_damage(args.entity, args.fall_distance, 1.0);
        }
    }

    fn random_tick(&self, args: RandomTickArgs<'_>) {
        let state_id = args.world.get_block_state_id(args.position);
        let mut props = FarmlandProperties::from_state_id(state_id);
        if args.world.is_raining_at(&args.position.up())
            || is_water_nearby(args.world, args.position)
        {
            if props.moisture < 7 {
                let mut new_moisture = 7;
                if let Some(server) = args.world.server.upgrade() {
                    let mut event =
                        crate::plugin::api::events::block::moisture_change::MoistureChangeEvent::new(
                            *args.position,
                            args.world.clone(),
                            new_moisture,
                        );
                    server.plugin_manager.fire_blocking(&server, &mut event);
                    if event.cancelled {
                        return;
                    }
                    new_moisture = event.new_moisture;
                }
                props.moisture = new_moisture.clamp(0, 7) as u8;
                args.world.set_block_state(
                    args.position,
                    props.to_state_id(args.block),
                    BlockFlags::NOTIFY_LISTENERS,
                );
            }
        } else if props.moisture == 0 {
            if !args
                .world
                .get_block(&args.position.up())
                .has_tag(&tag::Block::MINECRAFT_MAINTAINS_FARMLAND)
                && crate::block::fade_allowed(args.world, args.position)
            {
                turn_to_dirt(args.world, args.position);
            }
        } else {
            let mut new_moisture = (props.moisture as i32 - 1).clamp(0, 7);
            if let Some(server) = args.world.server.upgrade() {
                let mut event =
                    crate::plugin::api::events::block::moisture_change::MoistureChangeEvent::new(
                        *args.position,
                        args.world.clone(),
                        new_moisture,
                    );
                server.plugin_manager.fire_blocking(&server, &mut event);
                if event.cancelled {
                    return;
                }
                new_moisture = event.new_moisture;
            }
            props.moisture = new_moisture.clamp(0, 7) as u8;
            args.world.set_block_state(
                args.position,
                props.to_state_id(args.block),
                BlockFlags::NOTIFY_LISTENERS,
            );
        }
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}

fn can_place_at(world: &dyn BlockAccessor, block_pos: &BlockPos) -> bool {
    let above_pos = block_pos.up();
    let state = world.get_block_state(&above_pos);
    !state.is_solid()
        || world
            .get_block(&above_pos)
            .has_tag(&tag::Block::MINECRAFT_MAINTAINS_FARMLAND)
}

fn is_water_nearby(world: &Arc<World>, block_pos: &BlockPos) -> bool {
    for dx in -4..=4 {
        for dy in 0..=1 {
            for dz in -4..=4 {
                let check_pos = block_pos.offset(Vector3 {
                    x: dx,
                    y: dy,
                    z: dz,
                });
                if world
                    .get_fluid(&check_pos)
                    .has_tag(&tag::Fluid::MINECRAFT_WATER)
                {
                    return true;
                }
            }
        }
    }
    false
}
