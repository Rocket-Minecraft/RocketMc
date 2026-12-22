use rocketmc_macros::{Event, cancellable};

/// An event that occurs when a non-player entity changes position during its movement step.
///
/// Players move on the client and are not covered. Only mobs and other living entities that
/// run `LivingEntity::tick_movement` fire it, and only when their position actually changed.
/// Cancelling puts the entity back at `from_*`.
#[cancellable]
#[derive(Event, Clone)]
pub struct EntityMoveEvent {
    /// Entity ID of the moving entity.
    pub entity_id: i32,
    /// Position before the move.
    pub from_x: f64,
    pub from_y: f64,
    pub from_z: f64,
    /// Position after the move.
    pub to_x: f64,
    pub to_y: f64,
    pub to_z: f64,
}

impl EntityMoveEvent {
    #[must_use]
    pub const fn new(entity_id: i32, from: (f64, f64, f64), to: (f64, f64, f64)) -> Self {
        Self {
            entity_id,
            from_x: from.0,
            from_y: from.1,
            from_z: from.2,
            to_x: to.0,
            to_y: to.1,
            to_z: to.2,
            cancelled: false,
        }
    }
}
