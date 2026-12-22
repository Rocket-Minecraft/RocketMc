use std::sync::Arc;

use rocketmc_data::Block;
use rocketmc_data::block_properties::HorizontalAxis;
use rocketmc_data::dimension::Dimension;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector2::Vector2;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::world::BlockFlags;

use super::World;

pub mod end;
pub mod nether;
pub mod poi;

pub use nether::{NetherPortal, PortalSearchResult};
pub use poi::PortalPoiStorage;

#[derive(Clone)]
pub struct SourcePortalInfo {
    pub lower_corner: BlockPos,
    pub axis: HorizontalAxis,
    pub width: u32,
    pub height: u32,
}

impl From<&PortalSearchResult> for SourcePortalInfo {
    fn from(result: &PortalSearchResult) -> Self {
        Self {
            lower_corner: result.lower_corner,
            axis: result.axis,
            width: result.width,
            height: result.height,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PortalType {
    Nether,
    End,
}

impl PortalType {
    pub fn get_portal_transition_time(
        &self,
        current_world: &World,
        entity: &dyn crate::entity::EntityBase,
    ) -> u32 {
        match self {
            Self::End => 0,
            Self::Nether => {
                let entity_type = entity.get_entity().entity_type;
                let level_info = current_world.level_info.load();
                match entity_type.id {
                    id if id == rocketmc_data::entity::EntityType::PLAYER.id => (current_world
                        .get_player_by_id(entity.get_entity().entity_id))
                    .map_or(80, |player| match player.gamemode.load() {
                        rocketmc_util::GameMode::Creative => {
                            level_info.game_rules.players_nether_portal_creative_delay as u32
                        }
                        _ => level_info.game_rules.players_nether_portal_default_delay as u32,
                    }),
                    _ => 0,
                }
            }
        }
    }

    #[expect(clippy::too_many_lines)]
    pub async fn get_portal_destination(
        &self,
        current_level: &World,
        dest_world: Arc<World>,
        caller: &dyn crate::entity::EntityBase,
        source_portal: Option<&SourcePortalInfo>,
        create_missing_portal: bool,
    ) -> Option<TeleportTransition> {
        match self {
            Self::End => {
                let is_end_portal = dest_world.dimension == Dimension::THE_END
                    || current_level.dimension == Dimension::THE_END;

                if is_end_portal {
                    if dest_world.dimension == Dimension::THE_END {
                        // Entering the End: spawn on the obsidian platform at (100, 49, 0) for players, or (100, 50, 0) for other entities
                        let is_player = caller
                            .get_living_entity()
                            .is_some_and(crate::entity::living::LivingEntity::is_player);
                        let y = if is_player { 49.0 } else { 50.0 };

                        let platform_pos = BlockPos::new(100, 49, 0);

                        // Ensure chunks covering the platform are loaded/generated
                        let center_chunk =
                            Vector2::new(platform_pos.0.x >> 4, platform_pos.0.z >> 4);
                        dest_world
                            .level
                            .get_or_fetch_chunk(center_chunk, |_| ())
                            .await;

                        // Generate/regenerate the obsidian platform (5x5 obsidian at Y=48, and 5x5x3 air above it)
                        for dx in -2..=2 {
                            for dz in -2..=2 {
                                for dy in -1..3 {
                                    let block = if dy == -1 {
                                        Block::OBSIDIAN
                                    } else {
                                        Block::AIR
                                    };
                                    let target_pos = BlockPos::new(
                                        platform_pos.0.x + dx,
                                        platform_pos.0.y + dy,
                                        platform_pos.0.z + dz,
                                    );
                                    dest_world.set_block_state(
                                        &target_pos,
                                        block.default_state.id,
                                        BlockFlags::NOTIFY_ALL,
                                    );
                                }
                            }
                        }

                        Some(TeleportTransition {
                            new_world: dest_world,
                            position: Vector3::new(100.5f64, y, 0.5f64),
                            yaw: Some(90.0f32),
                            pitch: None,
                        })
                    } else {
                        // Leaving the End through the exit portal: send the
                        // player back to their respawn point (bed, respawn
                        // anchor or world spawn), like vanilla's
                        // `triggerRespawnConstructor`. Non-player entities and
                        // players without a valid respawn point go to the
                        // world spawn.
                        if let Some(player) =
                            current_level.get_player_by_id(caller.get_entity().entity_id)
                        {
                            match player.client.as_ref() {
                                crate::net::ClientPlatform::Java(client) => {
                                    if let Ok(data) = client.serialize_packet(&rocketmc_protocol::java::client::play::CGameEvent::new(
                                        rocketmc_protocol::java::client::play::GameEvent::WinGame,
                                        1.0,
                                    )) {
                                        client.try_enqueue_packet(data);
                                    }
                                }
                                crate::net::ClientPlatform::Bedrock(client) => {
                                    if let Ok(data) = client.serialize_packet(
                                        &rocketmc_protocol::bedrock::client::CShowCredits {
                                            player_runtime_id: (caller.get_entity().entity_id
                                                as u64)
                                                .into(),
                                            credits_state: 0.into(),
                                        },
                                    ) {
                                        client.try_enqueue_packet(data);
                                    }
                                }
                            }
                        }

                        if let Some(player) =
                            current_level.get_player_by_id(caller.get_entity().entity_id)
                        {
                            if let Some(respawn) = player.calculate_respawn_point().await {
                                // Resolve the world of the respawn
                                // dimension; when that dimension is not
                                // loaded (disabled via `allow_nether` /
                                // `allow_end`), fall back to the world
                                // spawn instead of the (possibly foreign)
                                // respawn coordinates.
                                let respawn_world = if respawn.dimension == dest_world.dimension {
                                    Some(dest_world.clone())
                                } else {
                                    dest_world
                                        .server
                                        .upgrade()
                                        .map(|server| {
                                            server.get_world_from_dimension(&respawn.dimension)
                                        })
                                        .filter(|world| world.dimension == respawn.dimension)
                                };
                                if let Some(respawn_world) = respawn_world {
                                    return Some(TeleportTransition {
                                        new_world: respawn_world,
                                        position: respawn.position,
                                        yaw: Some(respawn.yaw),
                                        pitch: Some(respawn.pitch),
                                    });
                                }
                            } else {
                                // Like the death-respawn path: notify the
                                // player when their respawn point is broken
                                // and drop it, unless it was forced with
                                // `/spawnpoint`.
                                let (has_point, clear_point) = {
                                    let guard = player
                                        .respawn_point
                                        .lock()
                                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                                    match guard.as_ref() {
                                        Some(point) => (true, !point.force),
                                        None => (false, false),
                                    }
                                };
                                if has_point {
                                    player
                                        .send_client_packet(
                                            &rocketmc_protocol::java::client::play::CGameEvent::new(
                                                rocketmc_protocol::java::client::play::GameEvent::NoRespawnBlockAvailable,
                                                0.0,
                                            ),
                                        )
                                        .await;
                                    if clear_point {
                                        let mut guard = player
                                            .respawn_point
                                            .lock()
                                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                                        if let Some(point) = guard.as_ref()
                                            && !point.force
                                        {
                                            *guard = None;
                                        }
                                    }
                                }
                            }
                        }

                        // No usable respawn point: stand on the surface of the
                        // world spawn (not at the raw level-data `spawn_y`, which
                        // defaults to 200 and drops the player in the sky).
                        let position = dest_world.find_world_spawn_position().await;
                        let (spawn_yaw, spawn_pitch) = {
                            let info = dest_world.level_info.load();
                            (info.spawn_yaw, info.spawn_pitch)
                        };
                        Some(TeleportTransition {
                            new_world: dest_world,
                            position,
                            yaw: Some(spawn_yaw),
                            pitch: Some(spawn_pitch),
                        })
                    }
                } else {
                    None
                }
            }
            Self::Nether => {
                let pos = caller.get_entity().pos.load();
                let current_yaw = caller.get_entity().yaw.load();
                let dimensions = caller.get_entity().entity_dimension.load();
                let scale_factor_new = dest_world.dimension.coordinate_scale;
                let scale_factor_current = current_level.dimension.coordinate_scale;

                let teleportation_scale = scale_factor_current / scale_factor_new;
                let (clamped_x, clamped_z) = {
                    let worldborder = dest_world
                        .worldborder
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    worldborder.clamp_block(
                        (pos.x * teleportation_scale).floor() as i32,
                        (pos.z * teleportation_scale).floor() as i32,
                    )
                };

                let approximate_exit_pos =
                    BlockPos::new(clamped_x, pos.y.floor() as i32, clamped_z);
                let source_portal_axis = source_portal.map_or(HorizontalAxis::X, |p| p.axis);

                let mut exit_portal =
                    NetherPortal::search_for_portal(&dest_world, approximate_exit_pos).await;

                if exit_portal.is_none() && create_missing_portal {
                    let center_chunk =
                        Vector2::new(approximate_exit_pos.0.x >> 4, approximate_exit_pos.0.z >> 4);
                    for dx in -1..=1 {
                        for dz in -1..=1 {
                            let chunk_pos = Vector2::new(center_chunk.x + dx, center_chunk.y + dz);
                            dest_world.level.get_or_fetch_chunk(chunk_pos, |_| ()).await;
                        }
                    }

                    if let Some((build_pos, axis, is_fallback)) = NetherPortal::find_safe_location(
                        &dest_world,
                        approximate_exit_pos,
                        source_portal_axis,
                    ) {
                        NetherPortal::build_portal_frame(&dest_world, build_pos, axis, is_fallback);
                        exit_portal = Some(PortalSearchResult {
                            lower_corner: build_pos,
                            axis,
                            width: 2,
                            height: 3,
                        });
                    }
                }

                let (final_pos, yaw) = exit_portal.map_or_else(
                    || (approximate_exit_pos.0.to_f64(), None),
                    |exit_portal| {
                        let relative_offset = source_portal.map_or_else(
                            || Vector3::new(0.5, 0.0, 0.0),
                            |source| {
                                let source_result = PortalSearchResult {
                                    lower_corner: source.lower_corner,
                                    axis: source.axis,
                                    width: source.width,
                                    height: source.height,
                                };
                                source_result.entity_pos_in_portal(pos, &dimensions)
                            },
                        );
                        let target_pos =
                            exit_portal.calculate_exit_position(relative_offset, &dimensions);
                        let collision_free_pos =
                            exit_portal.find_open_position(&dest_world, target_pos, &dimensions);
                        let yaw = exit_portal
                            .calculate_teleport_yaw(current_yaw, source_portal.map(|p| p.axis));
                        (collision_free_pos, Some(yaw))
                    },
                );

                Some(TeleportTransition {
                    new_world: dest_world,
                    position: final_pos,
                    yaw,
                    pitch: None,
                })
            }
        }
    }
}

pub struct TeleportTransition {
    pub new_world: Arc<World>,
    pub position: Vector3<f64>,
    pub yaw: Option<f32>,
    pub pitch: Option<f32>,
}

pub struct PortalProcessor {
    pub portal_type: PortalType,
    pub entry_position: BlockPos,
    pub portal_time: u32,
    pub inside_portal_this_tick: bool,
    pub destination_world: Arc<World>,
    pub source_portal: Option<SourcePortalInfo>,
}

impl PortalProcessor {
    pub const fn new(
        portal_type: PortalType,
        entry_position: BlockPos,
        destination_world: Arc<World>,
    ) -> Self {
        Self {
            portal_type,
            entry_position,
            portal_time: 0,
            inside_portal_this_tick: true,
            destination_world,
            source_portal: None,
        }
    }

    pub const fn set_source_portal(&mut self, info: SourcePortalInfo) {
        self.source_portal = Some(info);
    }

    pub fn process_portal_teleportation(
        &mut self,
        current_world: &World,
        entity: &dyn crate::entity::EntityBase,
        allowed_to_teleport: bool,
    ) -> bool {
        if self.inside_portal_this_tick {
            self.inside_portal_this_tick = false;
            if allowed_to_teleport {
                self.portal_time += 1;
                let transition_time = self
                    .portal_type
                    .get_portal_transition_time(current_world, entity);
                self.portal_time >= transition_time
            } else {
                false
            }
        } else {
            self.decay_tick();
            false
        }
    }

    pub const fn decay_tick(&mut self) {
        self.portal_time = self.portal_time.saturating_sub(4);
    }

    #[must_use]
    pub const fn has_expired(&self) -> bool {
        self.portal_time == 0
    }
}
