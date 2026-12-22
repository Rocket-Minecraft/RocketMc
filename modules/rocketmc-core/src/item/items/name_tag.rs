use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::entity::EntityBase;
use crate::entity::player::Player;
use crate::item::{ItemBehaviour, ItemMetadata};
use rocketmc_data::data_component_impl::CustomNameImpl;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;

pub struct NameTagItem;

impl ItemMetadata for NameTagItem {
    fn ids() -> Box<[u16]> {
        [Item::NAME_TAG.id].into()
    }
}

impl ItemBehaviour for NameTagItem {
    fn use_on_entity(&self, item: &mut ItemStack, player: &Player, entity: Arc<dyn EntityBase>) {
        let raw_entity = entity.get_entity();
        if let Some(living) = entity.get_living_entity()
            && raw_entity.entity_type.saveable
            && living.entity.is_alive()
            && let Some(name) = item.get_data_component::<CustomNameImpl>()
        {
            // `PlayerNameEntityEvent`: handlers can cancel the naming or change the name.
            let mut name = name.name.clone();
            let world = raw_entity.world.load_full();
            if let Some(server) = world.server.upgrade()
                && let Some(player_arc) = world.get_player_by_id(player.entity_id())
            {
                let mut event =
                    crate::plugin::api::events::player::player_name_entity::PlayerNameEntityEvent {
                        player: player_arc,
                        entity_id: raw_entity.entity_id,
                        name,
                        cancelled: false,
                    };
                server.plugin_manager.fire_blocking(&server, &mut event);
                if event.cancelled {
                    return;
                }
                name = event.name;
            }
            raw_entity.set_custom_name(name);
            if let Some(mob) = entity.get_mob() {
                mob.get_mob_entity()
                    .persistence_required
                    .store(true, Ordering::Relaxed);
            }
            item.decrement_unless_creative(player.gamemode.load(), 1);
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
