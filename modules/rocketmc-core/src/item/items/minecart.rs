use std::sync::Arc;

use crate::block::registry::BlockActionResult;
use crate::entity::Entity;
use crate::entity::player::Player;
use crate::entity::vehicle::minecart::MinecartEntity;
use crate::item::{ItemBehaviour, ItemMetadata};
use crate::server::Server;
use rocketmc_data::BlockDirection;
use rocketmc_data::block_properties::{
    BlockProperties, PoweredRailLikeProperties, RailLikeProperties, RailShape, RailShapeStraight,
};
use rocketmc_data::data_component_impl::CustomNameImpl;
use rocketmc_data::entity::EntityType;
use rocketmc_data::game_event::GameEvent;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::tag::Taggable;
use rocketmc_data::{Block, tag};
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

pub struct MinecartItem;

impl MinecartItem {
    pub(crate) fn item_to_entity(item: &Item) -> &'static EntityType {
        match item.id {
            val if val == Item::MINECART.id => &EntityType::MINECART,
            val if val == Item::TNT_MINECART.id => &EntityType::TNT_MINECART,
            val if val == Item::CHEST_MINECART.id => &EntityType::CHEST_MINECART,
            val if val == Item::HOPPER_MINECART.id => &EntityType::HOPPER_MINECART,
            val if val == Item::FURNACE_MINECART.id => &EntityType::FURNACE_MINECART,
            val if val == Item::COMMAND_BLOCK_MINECART.id => &EntityType::COMMAND_BLOCK_MINECART,
            _ => {
                tracing::error!("Unknown minecart item ID: {}", item.id);
                &EntityType::MINECART
            }
        }
    }
}

impl MinecartItem {
    /// Vanilla `entity instanceof AbstractMinecart`.
    pub(crate) fn is_minecart_type(entity_type: &EntityType) -> bool {
        [
            &EntityType::MINECART,
            &EntityType::TNT_MINECART,
            &EntityType::CHEST_MINECART,
            &EntityType::HOPPER_MINECART,
            &EntityType::FURNACE_MINECART,
            &EntityType::COMMAND_BLOCK_MINECART,
            &EntityType::SPAWNER_MINECART,
        ]
        .iter()
        .any(|minecart| minecart.id == entity_type.id)
    }
}

impl ItemMetadata for MinecartItem {
    fn ids() -> Box<[u16]> {
        [
            Item::MINECART.id,
            Item::TNT_MINECART.id,
            Item::CHEST_MINECART.id,
            Item::HOPPER_MINECART.id,
            Item::FURNACE_MINECART.id,
            Item::COMMAND_BLOCK_MINECART.id,
        ]
        .into()
    }
}

impl ItemBehaviour for MinecartItem {
    fn use_on_block(
        &self,
        item: &mut ItemStack,
        player: &Player,
        location: BlockPos,
        _face: BlockDirection,
        _cursor_pos: Vector3<f32>,
        block: &Block,
        server: &Server,
    ) -> BlockActionResult {
        let world = player.world();

        if !block.has_tag(&tag::Block::MINECRAFT_RAILS) {
            return BlockActionResult::Fail;
        }
        let state_id = world.get_block_state_id(&location);
        let is_ascending = if PoweredRailLikeProperties::handles_block_id(block.id) {
            PoweredRailLikeProperties::from_state_id(state_id)
                .shape
                .is_ascending()
        } else {
            RailLikeProperties::from_state_id(state_id)
                .shape
                .is_ascending()
        };
        let height = if is_ascending { 0.5 } else { 0.0 };
        let rail_shape = if PoweredRailLikeProperties::handles_block_id(block.id) {
            match PoweredRailLikeProperties::from_state_id(state_id).shape {
                RailShapeStraight::NorthSouth => RailShape::NorthSouth,
                RailShapeStraight::EastWest => RailShape::EastWest,
                RailShapeStraight::AscendingEast => RailShape::AscendingEast,
                RailShapeStraight::AscendingWest => RailShape::AscendingWest,
                RailShapeStraight::AscendingNorth => RailShape::AscendingNorth,
                RailShapeStraight::AscendingSouth => RailShape::AscendingSouth,
            }
        } else {
            RailLikeProperties::from_state_id(state_id).shape
        };
        let entity_type = Self::item_to_entity(item.item);
        // Vanilla `MinecartItem.useOn` spawns the cart at the rail block's
        // centre: (x + 0.5, y + 0.0625 (+ 0.5 ascending), z + 0.5). `to_f64()`
        // is already that centre, so no extra offset on top — the previous
        // `pos.x + 0.5` put every cart half a block diagonally off the track.
        let pos = location.to_f64();
        let entity = Entity::new(
            world.clone(),
            Vector3::new(pos.x, pos.y + 0.0625 + height, pos.z),
            entity_type,
        );
        let minecart_entity = Arc::new(MinecartEntity::new(entity));
        // Vanilla copies the stack's custom name onto the spawned cart.
        if let Some(custom_name) = item.get_data_component::<CustomNameImpl>() {
            minecart_entity
                .vehicle
                .entity
                .set_custom_name(custom_name.name.clone());
        }
        if server.is_feature_enabled("minecraft:minecart_improvements") {
            minecart_entity.adjust_to_rails_on_spawn(location, rail_shape);

            // Vanilla `MinecartItem.useOn` with improved minecart movement:
            // carts no longer stack, so placing one where another cart
            // already is fails (and keeps the item).
            let bounds = minecart_entity.vehicle.entity.bounding_box.load();
            if world
                .get_entities_at_box(&bounds)
                .iter()
                .any(|other| Self::is_minecart_type(other.get_entity().entity_type))
            {
                return BlockActionResult::Fail;
            }
        }
        // A cancelled spawn (plugin event) must not consume the item or fire
        // the place game event.
        if !world.spawn_entity(minecart_entity) {
            return BlockActionResult::Fail;
        }
        world.emit_game_event(GameEvent::EntityPlace.name(), pos);
        item.decrement_unless_creative(player.gamemode.load(), 1);
        // `SuccessServer` makes the server send the hand-swing animation
        // (vanilla `InteractionResult.SUCCESS_SERVER`); plain `Success` left
        // the arm still, so placing a cart looked like nothing happened.
        BlockActionResult::SuccessServer
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
