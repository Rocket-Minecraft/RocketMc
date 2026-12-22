use rocketmc_data::game_event::GameEvent;
use rocketmc_util::math::{
    boundingbox::BoundingBox,
    position::{BlockPos, chunk_section_from_pos},
    vector3::Vector3,
};
use rocketmc_world::generation::section_coords::section_to_block;

use std::sync::Arc;

use super::{World, entity_islands, vibration};
use crate::entity::EntityBase;

pub struct GameEventContext<'a> {
    pub source_entity: Option<&'a dyn EntityBase>,
}

/// Vanilla sculk catalyst listener radius (8 blocks).
const CATALYST_LISTENER_RADIUS: i32 = 8;

pub trait GameEventListener {
    fn listener_position(&self) -> Vector3<f64>;

    fn listener_radius(&self) -> i32;

    fn handle_game_event(
        &self,
        world: &World,
        event: GameEvent,
        context: &GameEventContext<'_>,
        source_position: Vector3<f64>,
    ) -> bool;
}

fn notified_sections(center: BlockPos, radius: i32) -> (Vector3<i32>, Vector3<i32>) {
    (
        chunk_section_from_pos(&center.offset(Vector3::new(-radius, -radius, -radius))),
        chunk_section_from_pos(&center.offset(Vector3::new(radius, radius, radius))),
    )
}

/// The chunk sections whose listeners an event at `position` can notify.
#[must_use]
pub fn notified_area(position: Vector3<f64>, radius: i32) -> BoundingBox {
    let (section_min, section_max) = notified_sections(BlockPos::floored_v(position), radius);
    let block_min = |section: i32| f64::from(section_to_block(section));
    BoundingBox::new(
        Vector3::new(
            block_min(section_min.x),
            block_min(section_min.y),
            block_min(section_min.z),
        ),
        Vector3::new(
            block_min(section_max.x + 1),
            block_min(section_max.y + 1),
            block_min(section_max.z + 1),
        ),
    )
}

impl World {
    pub(super) fn post_game_event(
        self: &Arc<Self>,
        event: GameEvent,
        position: Vector3<f64>,
        context: &GameEventContext<'_>,
    ) {
        let radius = event.notification_radius();
        let center = BlockPos::floored_v(position);
        let (section_min, section_max) = notified_sections(center, radius);
        let area = notified_area(position, radius);
        self.notify_sculk_sensors(event, position, context);
        for entity in self.entity_index.query(self.entities.load_full(), area) {
            let Some(mob) = entity.get_mob() else {
                continue;
            };
            if !self
                .level
                .is_chunk_loaded(&entity.get_entity().chunk_pos.load())
            {
                continue;
            }
            mob.for_each_game_event_listener(&mut |listener| {
                let listener_block = BlockPos::floored_v(listener.listener_position());
                let section = chunk_section_from_pos(&listener_block);
                let listener_radius = listener.listener_radius();
                if section.x < section_min.x
                    || section.y < section_min.y
                    || section.z < section_min.z
                    || section.x > section_max.x
                    || section.y > section_max.y
                    || section.z > section_max.z
                    || listener_block.squared_distance(&center) > listener_radius * listener_radius
                {
                    return;
                }
                entity_islands::check_reached(entity.get_entity().entity_id);
                listener.handle_game_event(self, event, context, position);
            });
        }
    }
}

impl World {
    /// Fires `BlockReceiveGameEvent`; `false` means a plugin stopped the block from hearing it.
    fn block_receives_game_event(
        self: &Arc<Self>,
        position: BlockPos,
        event: GameEvent,
        context: &GameEventContext<'_>,
    ) -> bool {
        let Some(server) = self.server.upgrade() else {
            return true;
        };
        let source = context.source_entity.and_then(|source| {
            let uuid = source.get_entity().entity_uuid;
            self.get_player_by_uuid(uuid)
                .map(|player| player as Arc<dyn crate::entity::EntityBase>)
                .or_else(|| self.get_entity_by_uuid(uuid))
        });
        let mut plugin_event =
            crate::plugin::api::events::block::block_receive_game::BlockReceiveGameEvent::new(
                position,
                self.clone(),
                event.name().to_string(),
                source,
            );
        server
            .plugin_manager
            .fire_blocking(&server, &mut plugin_event);
        !plugin_event.cancelled
    }

    /// Vanilla sculk shrieker vibration listeners: shriekers within 8 blocks
    /// of the event (vanilla `SculkShriekerBlockEntity.VibrationUser.LISTENER_RADIUS`)
    /// that are not already shrieking record a candidate vibration, which the
    /// block entity tick resolves into a shriek once it has travelled.
    fn notify_sculk_shriekers(
        self: &Arc<Self>,
        event: GameEvent,
        position: Vector3<f64>,
        context: &GameEventContext<'_>,
    ) {
        use crate::block::entities::sculk_shrieker::SculkShriekerBlockEntity;
        use rocketmc_data::block_properties::SculkShriekerLikeProperties;
        use rocketmc_util::math::vector2::Vector2;

        const SHRIEKER_LISTENER_RADIUS: i32 = 8;

        // Vanilla `SculkShriekerBlockEntity.VibrationUser.canReceiveVibration`:
        // the vibration must have been caused by a player for the shrieker to
        // react at all.
        let Some(source) = context.source_entity else {
            return;
        };
        if vibration::try_get_player(self, source).is_none() {
            return;
        }

        let source_block = BlockPos::floored_v(position);
        let mut shriekers: Vec<BlockPos> = Vec::new();
        for chunk_x in ((source_block.0.x - 16) >> 4)..=((source_block.0.x + 16) >> 4) {
            for chunk_z in ((source_block.0.z - 16) >> 4)..=((source_block.0.z + 16) >> 4) {
                let Some(chunk) = self.block_entities.get(&Vector2::new(chunk_x, chunk_z)) else {
                    continue;
                };
                for (pos, entity) in chunk.iter() {
                    if entity
                        .as_any()
                        .downcast_ref::<SculkShriekerBlockEntity>()
                        .is_some()
                    {
                        shriekers.push(*pos);
                    }
                }
            }
        }

        for shrieker_pos in shriekers {
            let center = shrieker_pos.to_centered_f64();
            let distance = center.squared_distance_to_vec(&position).sqrt();
            if distance > f64::from(SHRIEKER_LISTENER_RADIUS) {
                continue;
            }

            // Vanilla `canReceiveVibration`: the shrieker must not already be
            // shrieking.
            let block = self.get_block(&shrieker_pos);
            if block.id != rocketmc_data::BlockId::SCULK_SHRIEKER {
                continue;
            }
            let state = self.get_block_state(&shrieker_pos);
            let props = SculkShriekerLikeProperties::from_state_id(state.id);
            if props.shrieking {
                continue;
            }
            if crate::entity::passive::allay::vibration::is_occluded(self, position, center) {
                continue;
            }
            let Some(entity) = self.get_block_entity(&shrieker_pos) else {
                continue;
            };
            let Some(shrieker) = entity.as_any().downcast_ref::<SculkShriekerBlockEntity>() else {
                continue;
            };
            // The plugin event fires with the vibration lock released.
            if shrieker
                .vibration
                .lock()
                .map_or(true, |data| data.current.is_some())
                || !self.block_receives_game_event(shrieker_pos, event, context)
            {
                continue;
            }
            let Ok(mut data) = shrieker.vibration.lock() else {
                continue;
            };

            // Vanilla `VibrationSystem.Listener.scheduleVibration`.
            data.add_candidate(
                vibration::VibrationInfo {
                    event,
                    distance: distance as f32,
                    pos: position,
                    source: context
                        .source_entity
                        .map(|source| source.get_entity().entity_uuid),
                },
                self.get_world_age(),
            );
        }
    }

    /// Vanilla sculk sensor `VibrationSystem.Listener`: sensors in range that can hear the
    /// event record a candidate. The block entity tick then picks the strongest candidate on
    /// the next tick and activates the sensor once the vibration has travelled its distance
    /// (`VibrationSystem.Ticker.tick`).
    fn notify_sculk_sensors(
        self: &Arc<Self>,
        event: GameEvent,
        position: Vector3<f64>,
        context: &GameEventContext<'_>,
    ) {
        use crate::block::entities::calibrated_sculk_sensor::CalibratedSculkSensorBlockEntity;
        use crate::block::entities::sculk_catalyst::SculkCatalystBlockEntity;
        use crate::block::entities::sculk_sensor::SculkSensorBlockEntity;
        use crate::entity::player::advancement::trigger::AdvancementTrigger;
        use rocketmc_data::tag;
        use rocketmc_util::math::vector2::Vector2;

        // Vanilla `CatalystListener` reacts to ENTITY_DIE only — the dying
        // mob's experience reward becomes sculk charge (radius 8).
        if event == GameEvent::EntityDie {
            let source_block = BlockPos::floored_v(position);
            let mut catalysts: Vec<BlockPos> = Vec::new();
            for chunk_x in ((source_block.0.x - 16) >> 4)..=((source_block.0.x + 16) >> 4) {
                for chunk_z in ((source_block.0.z - 16) >> 4)..=((source_block.0.z + 16) >> 4) {
                    let Some(chunk) = self.block_entities.get(&Vector2::new(chunk_x, chunk_z))
                    else {
                        continue;
                    };
                    for (pos, entity) in chunk.iter() {
                        if entity
                            .as_any()
                            .downcast_ref::<SculkCatalystBlockEntity>()
                            .is_some()
                        {
                            catalysts.push(*pos);
                        }
                    }
                }
            }
            let charge = context
                .source_entity
                .filter(|source| source.get_living_entity().is_some())
                .map_or(0, |source| source.get_experience_reward(None) as i32);
            for catalyst_pos in catalysts {
                if catalyst_pos
                    .to_centered_f64()
                    .squared_distance_to_vec(&position)
                    .sqrt()
                    > CATALYST_LISTENER_RADIUS as f64
                {
                    continue;
                }
                let Some(entity) = self.get_block_entity(&catalyst_pos) else {
                    continue;
                };
                let Some(catalyst) = entity.as_any().downcast_ref::<SculkCatalystBlockEntity>()
                else {
                    continue;
                };
                catalyst.receive_charge(self, source_block, charge);
            }
        }

        // Vanilla `SculkShriekerBlockEntity` is also a game-event listener
        // (`#minecraft:shrieker_can_listen`, radius 8): when a sculk sensor's
        // tendrils click within range, the shrieker shrieks in response. This
        // is the echo propagation from sensors to shriekers. This must run
        // before the sensor frequency filter: `sculk_sensor_tendrils_clicking`
        // has no vibration frequency, so the filter would drop it and no
        // shrieker (and so no warden) would ever be triggered.
        if tag::GameEvent::MINECRAFT_SHRIEKER_CAN_LISTEN
            .0
            .contains(&event.name())
        {
            self.notify_sculk_shriekers(event, position, context);
            return;
        }

        if vibration::vibration_frequency(event).is_none() {
            return;
        }

        let source_block = BlockPos::floored_v(position);
        let mut sensors: Vec<(BlockPos, f64)> = Vec::new();
        for chunk_x in ((source_block.0.x - 16) >> 4)..=((source_block.0.x + 16) >> 4) {
            for chunk_z in ((source_block.0.z - 16) >> 4)..=((source_block.0.z + 16) >> 4) {
                let Some(chunk) = self.block_entities.get(&Vector2::new(chunk_x, chunk_z)) else {
                    continue;
                };
                for (pos, entity) in chunk.iter() {
                    let range = if entity
                        .as_any()
                        .downcast_ref::<CalibratedSculkSensorBlockEntity>()
                        .is_some()
                    {
                        16.0
                    } else if entity
                        .as_any()
                        .downcast_ref::<SculkSensorBlockEntity>()
                        .is_some()
                    {
                        8.0
                    } else {
                        continue;
                    };
                    sensors.push((*pos, range));
                }
            }
        }

        for (sensor_pos, range) in sensors {
            let center = sensor_pos.to_centered_f64();
            let distance = center.squared_distance_to_vec(&position).sqrt();
            if distance > range {
                continue;
            }

            // Vanilla `VibrationUser.isValidVibration` and the sensor's `canReceiveVibration`.
            if sensor_pos == source_block
                && matches!(event, GameEvent::BlockDestroy | GameEvent::BlockPlace)
            {
                continue;
            }
            if let Some(source) = context.source_entity {
                if source.is_spectator() {
                    continue;
                }
                if source.is_stepping_carefully()
                    && tag::GameEvent::MINECRAFT_IGNORE_VIBRATIONS_SNEAKING
                        .0
                        .contains(&event.name())
                {
                    // A sneaking player that the sensor would have heard avoided it.
                    if let Some(player) = source.get_player() {
                        player.trigger_advancement(AdvancementTrigger::AvoidVibration);
                    }
                    continue;
                }
                if source.dampens_vibrations() {
                    continue;
                }
            }
            if crate::entity::passive::allay::vibration::is_occluded(self, position, center) {
                continue;
            }

            // Vanilla `canReceiveVibration`: the sensor must be inactive and not
            // already have a vibration in flight.
            let block = self.get_block(&sensor_pos);
            if !crate::block::blocks::redstone::sculk_sensor::sensor_can_activate(
                self,
                &sensor_pos,
                block,
            ) {
                continue;
            }
            let Some(entity) = self.get_block_entity(&sensor_pos) else {
                continue;
            };
            // The plugin event fires with the vibration lock released.
            if vibration::sensor_vibration_data(&entity).is_none_or(|data| data.current.is_some())
                || !self.block_receives_game_event(sensor_pos, event, context)
            {
                continue;
            }
            let Some(mut data) = vibration::sensor_vibration_data(&entity) else {
                continue;
            };

            // Vanilla `VibrationSystem.Listener.scheduleVibration`.
            data.add_candidate(
                vibration::VibrationInfo {
                    event,
                    distance: distance as f32,
                    pos: position,
                    source: context
                        .source_entity
                        .map(|source| source.get_entity().entity_uuid),
                },
                self.get_world_age(),
            );
        }
    }
}
