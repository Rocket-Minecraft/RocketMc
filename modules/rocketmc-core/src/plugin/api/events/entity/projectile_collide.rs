use rocketmc_macros::{Event, cancellable};
use rocketmc_util::math::vector3::Vector3;

/// An event that occurs when a projectile is about to hit an entity.
///
/// Fires for thrown items, arrows and tridents once the entity is the closest candidate on the
/// projectile's path. Cancelling lets the projectile pass through that entity and keep flying.
/// It does not fire for block hits (see `ProjectileHitEvent`).
#[cancellable]
#[derive(Event, Clone)]
pub struct ProjectileCollideEvent {
    /// The ID of the projectile entity.
    pub entity_id: i32,
    /// The ID of the entity it is about to hit.
    pub collided_entity_id: i32,
    /// The point on the entity's expanded box where the path enters it.
    pub hit_position: Vector3<f64>,
}

impl ProjectileCollideEvent {
    #[must_use]
    pub const fn new(entity_id: i32, collided_entity_id: i32, hit_position: Vector3<f64>) -> Self {
        Self {
            entity_id,
            collided_entity_id,
            hit_position,
            cancelled: false,
        }
    }
}
