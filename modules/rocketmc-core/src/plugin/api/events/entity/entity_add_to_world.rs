use rocketmc_macros::Event;
use rocketmc_util::math::vector3::Vector3;

/// An event that occurs after an entity has been added to a world's entity list.
///
/// Fires for every addition: fresh spawns and entities restored from a loaded chunk.
/// It is not cancellable. Players are not covered, and neither are live-only parts such as
/// ender dragon hitboxes. An entity dropped for a duplicate UUID is never added, so it does not fire.
#[derive(Event, Clone)]
pub struct EntityAddToWorldEvent {
    /// The ID of the entity.
    pub entity_id: i32,

    /// The registry name of the entity type.
    pub entity_type: String,

    /// The position of the entity when it was added.
    pub position: Vector3<f64>,

    /// The folder name of the world the entity was added to.
    pub world_name: String,
}

impl EntityAddToWorldEvent {
    #[must_use]
    pub const fn new(
        entity_id: i32,
        entity_type: String,
        position: Vector3<f64>,
        world_name: String,
    ) -> Self {
        Self {
            entity_id,
            entity_type,
            position,
            world_name,
        }
    }
}
