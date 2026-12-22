pub mod armor_stand;
pub mod cushion;
pub mod display;
pub mod end_crystal;
pub mod item_frame;
pub mod leash_knot;
pub mod mannequin;
pub mod painting;

use std::sync::Arc;

use crate::entity::{Entity, EntityBase};
use crate::plugin::api::events::hanging::{
    hanging_break::HangingBreakEvent, hanging_break_by_entity::HangingBreakByEntityEvent,
};

/// Fires the hanging-break events for a painting, item frame or leash knot that is about to be
/// removed. Returns `false` when a handler cancelled the break.
///
/// `HangingBreakEvent` always fires (with the remover when there is one). When an entity caused
/// the break, `HangingBreakByEntityEvent` fires too, after it. Either one cancelling stops the
/// break. Unlike Bukkit there is no `cause` field, so handlers that care about the cause only
/// see whether a remover exists.
pub fn hanging_break_allowed(hanging: &Entity, remover: Option<&dyn EntityBase>) -> bool {
    let world = hanging.world.load_full();
    let Some(server) = world.server.upgrade() else {
        return true;
    };
    let Some(entity) = world.get_entity_by_id(hanging.entity_id) else {
        return true;
    };
    let remover: Option<Arc<dyn EntityBase>> =
        remover.and_then(|r| world.get_entity_by_id(r.get_entity().entity_id));

    let mut event = HangingBreakEvent::new(entity.clone(), remover.clone());
    server.plugin_manager.fire_blocking(&server, &mut event);
    if event.cancelled {
        return false;
    }

    if let Some(remover) = remover {
        let mut by_entity = HangingBreakByEntityEvent::new(entity, remover);
        server.plugin_manager.fire_blocking(&server, &mut by_entity);
        if by_entity.cancelled {
            return false;
        }
    }
    true
}
