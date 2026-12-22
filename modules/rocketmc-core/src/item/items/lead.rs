use std::sync::Arc;

use crate::block::registry::BlockActionResult;
use crate::entity::EntityBase;
use crate::entity::decoration::leash_knot::LeashKnotEntity;
use crate::entity::player::Player;
use crate::item::{ItemBehaviour, ItemMetadata};
use crate::server::Server;
use rocketmc_data::Block;
use rocketmc_data::BlockDirection;
use rocketmc_data::game_event::GameEvent;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::Taggable;
use rocketmc_util::math::boundingbox::{BoundingBox, EntityDimensions};
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

pub struct LeadItem;

impl ItemMetadata for LeadItem {
    fn ids() -> Box<[u16]> {
        [Item::LEAD.id].into()
    }
}

impl ItemBehaviour for LeadItem {
    fn use_on_block(
        &self,
        _item: &mut ItemStack,
        player: &Player,
        location: BlockPos,
        face: BlockDirection,
        _cursor_pos: Vector3<f32>,
        block: &Block,
        _server: &Server,
    ) -> BlockActionResult {
        if !block.has_tag(&rocketmc_data::tag::Block::MINECRAFT_FENCES) {
            return BlockActionResult::Pass;
        }

        let world = player.world();
        let center = Vector3::new(
            f64::from(location.0.x) + 0.5,
            f64::from(location.0.y) + 0.5,
            f64::from(location.0.z) + 0.5,
        );

        let search_dim = EntityDimensions {
            width: 32.0,
            height: 32.0,
            eye_height: 16.0,
        };

        let search_box =
            BoundingBox::new_from_pos(center.x, center.y - 16.0, center.z, &search_dim);

        let player_id = player.entity_id();
        let entities = world.get_entities_at_box(&search_box);

        let mut any_leashed = false;
        let mut knot: Option<Arc<dyn EntityBase>> = None;

        for entity_base in entities {
            let ent = entity_base.get_entity();
            let is_leashed_to_player = ent
                .leashed_to
                .try_lock()
                .ok()
                .and_then(|guard| {
                    guard
                        .as_ref()
                        .and_then(std::sync::Weak::upgrade)
                        .map(|holder| holder.get_entity().entity_id == player_id)
                })
                .unwrap_or(false);

            if is_leashed_to_player {
                if knot.is_none() {
                    // `HangingPlaceEvent` fires only for a knot that is newly created; a
                    // cancel leaves every lead attached to the player.
                    knot = LeashKnotEntity::get_knot(&world, location).or_else(|| {
                        LeashKnotEntity::create_knot_checked(
                            &world,
                            location,
                            world.get_player_by_id(player_id),
                            face,
                        )
                    });
                    if knot.is_none() {
                        break;
                    }
                }
                if let Some(k) = &knot {
                    ent.leash_to(k.clone());
                    any_leashed = true;
                }
            }
        }

        if any_leashed {
            world.play_sound(Sound::ItemLeadTied, SoundCategory::Neutral, &center);
            world.emit_game_event(GameEvent::BlockAttach.name(), center);
            BlockActionResult::SuccessServer
        } else {
            BlockActionResult::Pass
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
