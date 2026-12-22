use rocketmc_macros::{Event, cancellable};

/// An event that occurs when an entity targets a living entity.
#[cancellable]
#[derive(Event, Clone)]
pub struct EntityTargetLivingEntityEvent {
    /// The ID of the targeting entity.
    pub entity_id: i32,

    /// The ID of the target living entity. Handlers may change it to another living entity.
    pub target_id: Option<i32>,

    /// The targeting reason, see `TargetReason::as_str`.
    pub reason: String,
}

impl EntityTargetLivingEntityEvent {
    #[must_use]
    pub const fn new(entity_id: i32, target_id: Option<i32>, reason: String) -> Self {
        Self {
            entity_id,
            target_id,
            reason,
            cancelled: false,
        }
    }
}
