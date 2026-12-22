#[allow(clippy::wildcard_imports)]
use super::*;
use rocketmc_protocol::java::server::play::SSetStructureBlock;

use crate::block::entities::structure_block::StructureBlockBlockEntity;
use rocketmc_data::Block;
use rocketmc_data::block_properties::{StructureBlockLikeProperties, StructureblockMode};
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::world::BlockFlags;

impl JavaClient {
    #[allow(clippy::too_many_lines)]
    pub fn handle_set_structure_block(&self, player: &Player, packet: &SSetStructureBlock<'_>) {
        // Mirrors vanilla's `canUseGameMasterBlocks` guard: creative mode and
        // permission level 2 are both required to edit a structure block.
        if !player.is_creative() || player.permission_lvl.load() < PermissionLvl::Two {
            return;
        }

        let pos = BlockPos::new(
            packet.location.0.x,
            packet.location.0.y,
            packet.location.0.z,
        );
        let world = player.world();
        if world.get_block(&pos) != &Block::STRUCTURE_BLOCK {
            return;
        }

        let Some(block_entity) = world.get_block_entity(&pos) else {
            warn!(
                "Player {} tried to edit a structure block without a block entity at {:?}",
                player.gameprofile.name, pos
            );
            return;
        };
        if block_entity.resource_location() != StructureBlockBlockEntity::ID {
            warn!(
                "Player {} tried to edit a non-structure block entity at {:?}",
                player.gameprofile.name, pos
            );
            return;
        }
        let Some(structure) = block_entity
            .as_any()
            .downcast_ref::<StructureBlockBlockEntity>()
        else {
            return;
        };

        let mode = match packet.mode.0 {
            0 => (StructureblockMode::Save, "SAVE"),
            1 => (StructureblockMode::Load, "LOAD"),
            2 => (StructureblockMode::Corner, "CORNER"),
            3 => (StructureblockMode::Data, "DATA"),
            _ => {
                warn!(
                    "Player {} sent an invalid structure block mode",
                    player.gameprofile.name
                );
                return;
            }
        };
        let mirror = match packet.mirror.0 {
            0 => "NONE",
            1 => "LEFT_RIGHT",
            2 => "FRONT_BACK",
            _ => {
                warn!(
                    "Player {} sent an invalid structure block mirror",
                    player.gameprofile.name
                );
                return;
            }
        };
        let rotation = match packet.rotation.0 {
            0 => "NONE",
            1 => "CLOCKWISE_90",
            2 => "CLOCKWISE_180",
            3 => "COUNTERCLOCKWISE_90",
            _ => {
                warn!(
                    "Player {} sent an invalid structure block rotation",
                    player.gameprofile.name
                );
                return;
            }
        };

        // The included WASM packet adapter confirms that these three dimensions,
        // integrity, seed, and flags are the wire fields sent by the client.
        let size_x: i32 = match packet.size_x.try_into() {
            Ok(value) => value,
            Err(_) => return,
        };
        let size_y: i32 = match packet.size_y.try_into() {
            Ok(value) => value,
            Err(_) => return,
        };
        let size_z: i32 = match packet.size_z.try_into() {
            Ok(value) => value,
            Err(_) => return,
        };
        // Vanilla structure blocks cap each dimension at 48 blocks.
        let size_x = size_x.clamp(0, 48);
        let size_y = size_y.clamp(0, 48);
        let size_z = size_z.clamp(0, 48);
        let integrity: f32 = if packet.integrity.is_finite() {
            packet.integrity.clamp(0.0, 1.0)
        } else {
            return;
        };
        let seed: i64 = match packet.seed.0.try_into() {
            Ok(value) => value,
            Err(_) => return,
        };
        let flags: u8 = match packet.flags.try_into() {
            Ok(value) => value,
            Err(_) => return,
        };

        *structure
            .name
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = packet.name.to_string();
        *structure
            .author
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = player.gameprofile.name.clone();
        *structure
            .metadata
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = packet.metadata.to_string();
        *structure
            .pos_x
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            i32::from(packet.offset_x).clamp(-48, 48);
        *structure
            .pos_y
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            i32::from(packet.offset_y).clamp(-48, 48);
        *structure
            .pos_z
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            i32::from(packet.offset_z).clamp(-48, 48);
        *structure
            .size_x
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = size_x;
        *structure
            .size_y
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = size_y;
        *structure
            .size_z
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = size_z;
        *structure
            .rotation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = rotation.to_string();
        *structure
            .mirror
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = mirror.to_string();
        *structure
            .mode
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = mode.1.to_string();
        *structure
            .ignore_entities
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = flags & 0x01 != 0;
        *structure
            .show_air
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = flags & 0x02 != 0;
        *structure
            .show_bounding_box
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = flags & 0x04 != 0;
        *structure
            .integrity
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = integrity;
        *structure
            .seed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = seed;

        // Keep the block state's `mode` property consistent with the block entity.
        let mut properties =
            StructureBlockLikeProperties::from_state_id(world.get_block_state_id(&pos));
        properties.r#mode = mode.0;
        world.set_block_state(
            &pos,
            properties.to_state_id(&Block::STRUCTURE_BLOCK),
            BlockFlags::NOTIFY_ALL,
        );
        world.update_block_entity(&block_entity);

        // Action 0 is the vanilla settings-update action. Save/load/size-detection
        // commands require the server-side template IO pipeline; do not pretend to
        // have completed them here.
        if packet.action.0 != 0 {
            warn!(
                "Structure block action {} at {:?} is not implemented yet; settings were updated",
                packet.action.0, pos
            );
        }
    }
}
