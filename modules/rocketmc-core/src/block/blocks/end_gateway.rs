use std::sync::Arc;

use rocketmc_data::entity::EntityType;
use rocketmc_macros::rocketmc_block;
use rocketmc_util::math::position::BlockPos;

use crate::block::entities::end_gateway::EndGatewayBlockEntity;
use crate::block::{BlockBehaviour, OnEntityCollisionArgs, OnSyncedBlockEventArgs, PlacedArgs};
use crate::entity::EntityBase;
use crate::world::World;

#[rocketmc_block("minecraft:end_gateway")]
pub struct EndGatewayBlock;

impl EndGatewayBlock {
    /// Teleports an entity through this gateway if it is off cooldown, like
    /// vanilla `EndGatewayBlock.tryTeleportEntity`. Shared by the entity-collision
    /// path and the 26.3 spectator right-click interaction.
    ///
    /// The destination is resolved on an async task: a fresh gateway's exit
    /// search runs ~1000 blocks out into chunks nobody has loaded yet, and
    /// every block read/write of the exit scan silently no-ops on unloaded
    /// chunks — which used to drop entities (and ender pearls, teleporting
    /// their thrower) high above the void instead of onto a generated island.
    pub fn try_teleport_entity(world: &Arc<World>, position: &BlockPos, entity: &dyn EntityBase) {
        let entity_ref = entity.get_entity();
        if entity_ref
            .portal_cooldown
            .load(std::sync::atomic::Ordering::Relaxed)
            > 0
        {
            return;
        }

        let Some(block_entity) = world.get_block_entity(position) else {
            return;
        };
        let Some(end_gateway) = block_entity
            .as_any()
            .downcast_ref::<EndGatewayBlockEntity>()
        else {
            return;
        };

        if end_gateway.is_cooling_down() {
            return;
        }

        end_gateway.trigger_cooldown(world, *position);

        let Some(server) = world.server.upgrade() else {
            return;
        };
        let world = world.clone();
        let position = *position;
        let entity_id = entity_ref.entity_id;
        let entity_uuid = entity_ref.entity_uuid;
        server.spawn_task(async move {
            let Some(entity) = world.get_entity_by_id(entity_id) else {
                return;
            };
            if entity.get_entity().entity_uuid != entity_uuid {
                return;
            }
            // Re-borrow the gateway from the shared block entity Arc — the
            // borrow from the collision tick cannot cross the await points.
            let Some(end_gateway) = block_entity
                .as_any()
                .downcast_ref::<EndGatewayBlockEntity>()
            else {
                return;
            };
            if let Some(destination) = end_gateway.get_portal_position(&world, position).await {
                // Vanilla `TheEndGatewayBlockEntity.teleportEntity`: an ender pearl that
                // flies into a gateway sends its thrower through and is discarded. Moving
                // the pearl itself instead dropped it at the far exit, where it later
                // landed and teleported the thrower a second time.
                let teleported = if entity.get_entity().entity_type == &EntityType::ENDER_PEARL {
                    match entity.get_owner_entity() {
                        Some(owner) => {
                            entity.get_entity().remove();
                            owner
                        }
                        None => entity,
                    }
                } else {
                    entity
                };
                let entity_inner = teleported.get_entity();
                let yaw = entity_inner.yaw.load();
                let pitch = entity_inner.pitch.load();
                // Vanilla `setPortalCooldown`: the traveller must not be sent straight back
                // by a gateway at the other end.
                entity_inner.portal_cooldown.store(
                    entity_inner.default_portal_cooldown(),
                    std::sync::atomic::Ordering::Relaxed,
                );
                teleported.teleport(destination, Some(yaw), Some(pitch), world.clone());
            }
        });
    }
}

impl BlockBehaviour for EndGatewayBlock {
    fn on_entity_collision(&self, args: OnEntityCollisionArgs<'_>) {
        Self::try_teleport_entity(args.world, args.position, args.entity);
    }

    fn on_synced_block_event(&self, args: OnSyncedBlockEventArgs<'_>) -> bool {
        if let Some(block_entity) = args.world.get_block_entity(args.position)
            && let Some(end_gateway) = block_entity
                .as_any()
                .downcast_ref::<EndGatewayBlockEntity>()
        {
            end_gateway.trigger_event(args.r#type, args.data)
        } else {
            args.r#type == EndGatewayBlockEntity::EVENT_COOLDOWN
        }
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        let block_entity = EndGatewayBlockEntity::new(*args.position);
        args.world.add_block_entity(Arc::new(block_entity));
    }
}
