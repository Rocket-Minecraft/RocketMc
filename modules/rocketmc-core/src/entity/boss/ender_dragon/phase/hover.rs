use super::{EnderDragonPhase, Phase};
use crate::entity::boss::ender_dragon::EnderDragonEntity;

/// Vanilla `HoverPhase`: hold the current position.
pub struct HoverPhase;

impl Phase for HoverPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::Hover
    }

    fn is_sitting_or_hovering(&self) -> bool {
        true
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        dragon.phase_state().path_target = None;
    }

    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let pos = dragon.pos();
        let mut state = dragon.phase_state();
        if state.path_target.is_none() {
            state.path_target = Some(pos);
        }
    }

    fn max_y_acceleration(&self) -> f32 {
        1.0
    }
}
