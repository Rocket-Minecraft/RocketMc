use rocketmc_macros::{Event, cancellable};

/// An event that occurs when a slime splits into smaller slimes.
#[cancellable]
#[derive(Event, Clone)]
pub struct SlimeSplitEvent {
    /// The ID of the parent slime entity.
    pub entity_id: i32,

    /// The number of smaller slimes created.
    pub count: i32,
}

impl SlimeSplitEvent {
    #[must_use]
    pub const fn new(entity_id: i32, count: i32) -> Self {
        Self {
            entity_id,
            count,
            cancelled: false,
        }
    }
}
