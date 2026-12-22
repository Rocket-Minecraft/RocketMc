use rocketmc_macros::{Event, cancellable};

/// Why a mob picked or dropped its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetReason {
    /// Nearest player in range.
    ClosestPlayer,
    /// Nearest non-player in range.
    ClosestEntity,
    /// Wild animal hunting prey (wolves, cats).
    RandomTarget,
    /// Hit back at its attacker.
    TargetAttackedEntity,
    /// Joined a nearby ally that was attacked.
    TargetAttackedNearbyEntity,
    /// Defends its owner from an attacker.
    TargetAttackedOwner,
    /// Attacks what its owner attacked.
    OwnerAttackedTarget,
    /// Zombified piglin joining an angry neighbour.
    PigZombieTarget,
    /// Restored or refreshed anger.
    Angry,
    /// Target lost, out of reach, or given up.
    ForgotTarget,
    /// Dropped while fleeing.
    Fleeing,
    /// An illusioner mirror image inheriting the caster's target.
    IllusionerCastSpell,
    Unknown,
}

impl TargetReason {
    /// The `snake_case` name used by events that carry the reason as a string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClosestPlayer => "closest_player",
            Self::ClosestEntity => "closest_entity",
            Self::RandomTarget => "random_target",
            Self::TargetAttackedEntity => "target_attacked_entity",
            Self::TargetAttackedNearbyEntity => "target_attacked_nearby_entity",
            Self::TargetAttackedOwner => "target_attacked_owner",
            Self::OwnerAttackedTarget => "owner_attacked_target",
            Self::PigZombieTarget => "pig_zombie_target",
            Self::Angry => "angry",
            Self::ForgotTarget => "forgot_target",
            Self::Fleeing => "fleeing",
            Self::IllusionerCastSpell => "illusioner_cast_spell",
            Self::Unknown => "unknown",
        }
    }
}

/// An event that occurs when a mob targets another entity or drops its target.
///
/// Cancelling keeps the old target. `target_id` may be changed to any living entity.
#[cancellable]
#[derive(Event, Clone)]
pub struct EntityTargetEvent {
    /// The ID of the targeting entity.
    pub entity_id: i32,

    /// The ID of the target entity, if any.
    pub target_id: Option<i32>,

    pub reason: TargetReason,
}

impl EntityTargetEvent {
    #[must_use]
    pub const fn new(entity_id: i32, target_id: Option<i32>, reason: TargetReason) -> Self {
        Self {
            entity_id,
            target_id,
            reason,
            cancelled: false,
        }
    }
}
