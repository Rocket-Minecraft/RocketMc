use rocketmc_macros::{Event, cancellable};

/// An event that occurs when a mob jumps (AI, swimming or the jump control).
///
/// Players jump on the client and are covered by `PlayerJumpEvent`, horses
/// by `HorseJumpEvent`. Cancelling stops the jump from happening.
#[cancellable]
#[derive(Event, Clone)]
pub struct EntityJumpEvent {
    /// Entity ID of the jumping mob.
    pub entity_id: i32,
}

impl EntityJumpEvent {
    #[must_use]
    pub const fn new(entity_id: i32) -> Self {
        Self {
            entity_id,
            cancelled: false,
        }
    }
}
