//! Ender dragon phases, ported from vanilla's `EnderDragonPhase` classes.
//!
//! The variants carry vanilla's names and registry ids. Phases are stateless;
//! the state vanilla keeps in each phase instance lives in [`PhaseState`] on
//! the dragon.
//!
//! Locking: a phase must not hold the guard from
//! [`EnderDragonEntity::phase_state`] while calling
//! [`EnderDragonEntity::set_phase`], because `begin` and `end` lock it again.

use crate::entity::boss::ender_dragon::{DragonPath, EnderDragonEntity};
use rocketmc_util::math::vector3::Vector3;
use std::sync::Arc;
use uuid::Uuid;

mod charging_player;
mod dying;
mod holding_pattern;
mod hover;
mod landing;
mod landing_approach;
mod sitting_attacking;
mod sitting_flaming;
mod sitting_scanning;
mod strafe_player;
mod takeoff;

pub use charging_player::ChargingPlayerPhase;
pub use dying::DyingPhase;
pub use holding_pattern::HoldingPatternPhase;
pub use hover::HoverPhase;
pub use landing::LandingPhase;
pub use landing_approach::LandingApproachPhase;
pub use sitting_attacking::SittingAttackingPhase;
pub use sitting_flaming::SittingFlamingPhase;
pub use sitting_scanning::SittingScanningPhase;
pub use strafe_player::StrafePlayerPhase;
pub use takeoff::TakeoffPhase;

/// Working state of the phases (vanilla keeps these in the phase instances).
#[derive(Default)]
pub struct PhaseState {
    /// Vanilla `getPathTarget`: the point the dragon steers towards. `None`
    /// means the dragon does not move at all (the sitting phases).
    pub path_target: Option<Vector3<f64>>,
    /// The node path of the holding pattern, strafing, landing approach and
    /// takeoff phases. Every one of them resets it in `begin`.
    pub path: Option<DragonPath>,
    /// `HoldingPatternPhase.shouldFindNewPath`: circling direction, kept when
    /// the dragon leaves the pattern and comes back.
    pub holding_clockwise: bool,
    /// Player being strafed (`StrafePlayerPhase.target`).
    pub strafe_target: Option<Uuid>,
    /// `StrafePlayerPhase.seenTargetTimes`.
    pub seen_target_times: i32,
    /// `StrafePlayerPhase.shouldFindNewPath`.
    pub strafe_clockwise: bool,
    /// Tick counter of the sitting phases (`scanningTime`, `ticks`, `flameTicks`).
    pub ticks: i32,
    /// `SittingFlamingPhase.flameAttackCount`: breath attacks since landing.
    pub flame_attacks: i32,
    /// `TakeoffPhase.firstTick`.
    pub takeoff_first_tick: bool,
    /// `ChargingPlayerPhase.chargingTicks`.
    pub charging_ticks: i32,
    /// Entity id of the breath cloud of the current flame attack.
    pub breath_cloud: Option<i32>,
}

pub trait Phase: Send + Sync {
    fn get_type(&self) -> EnderDragonPhase;
    fn server_tick(&self, _dragon: &EnderDragonEntity) {}
    fn begin(&self, _dragon: &EnderDragonEntity) {}
    fn end(&self, _dragon: &EnderDragonEntity) {}
    /// Vanilla `isSittingOrHovering`.
    fn is_sitting_or_hovering(&self) -> bool {
        false
    }
    /// Vanilla `getMaxYAcceleration`.
    fn max_y_acceleration(&self) -> f32 {
        0.6
    }
    /// Vanilla `getYawAcceleration`.
    fn yaw_acceleration(&self, dragon: &EnderDragonEntity) -> f32 {
        dragon.default_yaw_acceleration()
    }
}

/// Phases with vanilla's registry ids (`EnderDragonPhase`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EnderDragonPhase {
    #[default]
    HoldingPattern = 0,
    StrafePlayer = 1,
    LandingApproach = 2,
    Landing = 3,
    Takeoff = 4,
    SittingFlaming = 5,
    SittingScanning = 6,
    SittingAttacking = 7,
    ChargingPlayer = 8,
    Dying = 9,
    Hover = 10,
}

impl EnderDragonPhase {
    /// Vanilla `isSittingOrHovering`: the perched phases and hovering.
    #[must_use]
    pub const fn is_sitting_or_hovering(self) -> bool {
        matches!(
            self,
            Self::SittingFlaming | Self::SittingScanning | Self::SittingAttacking | Self::Hover
        )
    }

    /// Phases in which the dragon's oversized collision box must not destroy
    /// blocks: everything around the podium, so the dragon does not smash the
    /// exit portal structure it lands on.
    #[must_use]
    pub const fn suppresses_block_breaking(self) -> bool {
        matches!(
            self,
            Self::Landing
                | Self::Takeoff
                | Self::SittingFlaming
                | Self::SittingScanning
                | Self::SittingAttacking
                | Self::Hover
                | Self::Dying
        )
    }

    /// The name plugins see in `EnderDragonChangePhaseEvent` (Bukkit `DragonPhase` in snake case).
    #[must_use]
    pub const fn event_name(self) -> &'static str {
        match self {
            Self::HoldingPattern => "circling",
            Self::StrafePlayer => "strafing",
            Self::LandingApproach => "fly_to_portal",
            Self::Landing => "land_on_portal",
            Self::Takeoff => "leave_portal",
            Self::SittingFlaming => "breath_attack",
            Self::SittingScanning => "search_for_breath_attack_target",
            Self::SittingAttacking => "roar_before_attack",
            Self::ChargingPlayer => "charge_player",
            Self::Dying => "dying",
            Self::Hover => "hover",
        }
    }

    #[must_use]
    pub fn from_event_name(name: &str) -> Option<Self> {
        Some(match name {
            "circling" => Self::HoldingPattern,
            "strafing" => Self::StrafePlayer,
            "fly_to_portal" => Self::LandingApproach,
            "land_on_portal" => Self::Landing,
            "leave_portal" => Self::Takeoff,
            "breath_attack" => Self::SittingFlaming,
            "search_for_breath_attack_target" => Self::SittingScanning,
            "roar_before_attack" => Self::SittingAttacking,
            "charge_player" => Self::ChargingPlayer,
            "dying" => Self::Dying,
            "hover" => Self::Hover,
            _ => return None,
        })
    }

    /// The id the client's `DATA_PHASE` expects, which is the vanilla
    /// registry id.
    #[must_use]
    pub const fn vanilla_network_id(self) -> i32 {
        self as i32
    }
}

pub struct PhaseManager {
    phases: [Arc<dyn Phase>; 11],
}

impl Default for PhaseManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PhaseManager {
    #[must_use]
    pub fn new() -> Self {
        // Indexed by `EnderDragonPhase as usize`.
        Self {
            phases: [
                Arc::new(HoldingPatternPhase),
                Arc::new(StrafePlayerPhase),
                Arc::new(LandingApproachPhase),
                Arc::new(LandingPhase),
                Arc::new(TakeoffPhase),
                Arc::new(SittingFlamingPhase),
                Arc::new(SittingScanningPhase),
                Arc::new(SittingAttackingPhase),
                Arc::new(ChargingPlayerPhase),
                Arc::new(DyingPhase),
                Arc::new(HoverPhase),
            ],
        }
    }

    #[must_use]
    pub fn get_phase(&self, phase_type: EnderDragonPhase) -> Arc<dyn Phase> {
        self.phases[phase_type as usize].clone()
    }
}

/// Vanilla `followPath`: aim at the node the path is currently at (with up to
/// 20 blocks of random height, so the dragon swoops) and step to the next.
pub(super) fn follow_path(state: &mut PhaseState) {
    let Some(path) = state.path.as_mut() else {
        return;
    };
    if path.is_finished() {
        return;
    }
    if let Some(node) = path.current_node() {
        path.next();
        state.path_target = Some(Vector3::new(
            node.x,
            node.y + f64::from(rand::random::<f32>() * 20.0),
            node.z,
        ));
    }
}
