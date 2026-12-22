use rocketmc_macros::{Event, cancellable};

/// An event that occurs when a sheep regrows its wool.
#[cancellable]
#[derive(Event, Clone)]
pub struct SheepRegrowWoolEvent {
    /// The ID of the sheep entity.
    pub entity_id: i32,
}

impl SheepRegrowWoolEvent {
    #[must_use]
    pub const fn new(entity_id: i32) -> Self {
        Self {
            entity_id,
            cancelled: false,
        }
    }
}
