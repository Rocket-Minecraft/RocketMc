use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::block::registry::BlockActionResult;
use crate::entity::decoration::item_frame::ItemFrameEntity;
use crate::entity::decoration::painting::PaintingEntity;
use crate::entity::player::Player;
use crate::entity::{Entity, EntityBase};
use crate::item::{ItemBehaviour, ItemMetadata};
use crate::plugin::api::events::hanging::hanging_place::HangingPlaceEvent;
use crate::server::Server;
use rocketmc_data::data_component_impl::PaintingVariantImpl;
use rocketmc_data::entity::EntityType;
use rocketmc_data::game_event::GameEvent;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::painting_variant::PaintingVariant;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::{Block, BlockDirection};
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

pub struct HangingEntityItem;

impl ItemMetadata for HangingEntityItem {
    fn ids() -> Box<[u16]> {
        [
            Item::PAINTING.id,
            Item::ITEM_FRAME.id,
            Item::GLOW_ITEM_FRAME.id,
        ]
        .into()
    }
}

impl HangingEntityItem {
    /// Fires `HangingPlaceEvent` for a painting or item frame that is about to be spawned.
    /// `location` is the block it is placed against. Returns `false` when a handler cancelled it.
    fn place_allowed(
        world: &Arc<crate::world::World>,
        entity: Arc<dyn EntityBase>,
        player: &Player,
        location: BlockPos,
        face: BlockDirection,
    ) -> bool {
        let Some(server) = world.server.upgrade() else {
            return true;
        };
        let mut event = HangingPlaceEvent::new(
            entity,
            world.get_player_by_id(player.entity_id()),
            location,
            face,
        );
        server.plugin_manager.fire_blocking(&server, &mut event);
        !event.cancelled
    }
}

impl ItemBehaviour for HangingEntityItem {
    fn use_on_block(
        &self,
        item: &mut ItemStack,
        player: &Player,
        location: BlockPos,
        face: BlockDirection,
        _cursor_pos: Vector3<f32>,
        _block: &Block,
        _server: &Server,
    ) -> BlockActionResult {
        let world = player.world();
        let target_pos = location.offset(face.to_offset());
        let pos = Vector3::new(
            f64::from(target_pos.0.x) + 0.5,
            f64::from(target_pos.0.y) + 0.5,
            f64::from(target_pos.0.z) + 0.5,
        );

        if item.item.id == Item::PAINTING.id {
            if face == BlockDirection::Up || face == BlockDirection::Down {
                return BlockActionResult::Fail;
            }

            let variant = if let Some(comp) = item.get_data_component::<PaintingVariantImpl>() {
                if let Some(v) = PaintingVariant::from_name(&comp.value) {
                    if !PaintingEntity::painting_fits(&world, location, face, v) {
                        return BlockActionResult::Consume;
                    }
                    v
                } else {
                    return BlockActionResult::Consume;
                }
            } else {
                let Some(v) = PaintingEntity::choose_variant(&world, location, face) else {
                    return BlockActionResult::Consume;
                };
                v
            };

            let spawn_pos = PaintingEntity::calculate_center_pos(
                location,
                face,
                variant.width(),
                variant.height(),
            );
            let entity = Entity::new(world.clone(), spawn_pos, &EntityType::PAINTING);
            entity
                .data
                .store(i32::from(face.to_index()), Ordering::Relaxed);
            let painting = Arc::new(PaintingEntity::new_with_variant(entity, variant));
            if !Self::place_allowed(&world, painting.clone(), player, location, face) {
                return BlockActionResult::Fail;
            }
            world.play_sound(
                Sound::EntityPaintingPlace,
                SoundCategory::Blocks,
                &spawn_pos,
            );
            world.emit_game_event(GameEvent::EntityPlace.name(), spawn_pos);
            world.spawn_entity(painting);
        } else {
            if !world.is_in_build_limit(target_pos) {
                return BlockActionResult::Fail;
            }
            let (support_block, support_state) = world.get_block_and_state(&location);
            let is_diode = face.is_horizontal()
                && (support_block == &Block::REPEATER || support_block == &Block::COMPARATOR);
            if !support_state.is_side_solid(face) && !support_state.is_solid() && !is_diode {
                return BlockActionResult::Consume;
            }

            let entity_type = if item.item.id == Item::GLOW_ITEM_FRAME.id {
                &EntityType::GLOW_ITEM_FRAME
            } else {
                &EntityType::ITEM_FRAME
            };

            let frame_pos = pos.sub(
                &face
                    .to_offset()
                    .to_f64()
                    .multiply(0.46875, 0.46875, 0.46875),
            );
            if PaintingEntity::overlaps_hanging(&world, frame_pos, face, 0.75, 0.75) {
                return BlockActionResult::Consume;
            }
            let entity = Entity::new(world.clone(), frame_pos, entity_type);
            let frame = ItemFrameEntity::new(entity);
            frame.set_facing(face);
            let sound = frame.get_place_sound();
            let frame_arc = Arc::new(frame);
            if !Self::place_allowed(&world, frame_arc.clone(), player, location, face) {
                return BlockActionResult::Fail;
            }
            world.play_sound(sound, SoundCategory::Blocks, &frame_pos);
            world.emit_game_event(GameEvent::EntityPlace.name(), frame_pos);
            world.spawn_entity(frame_arc);
        }
        item.decrement_unless_creative(player.gamemode.load(), 1);
        BlockActionResult::Success
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
