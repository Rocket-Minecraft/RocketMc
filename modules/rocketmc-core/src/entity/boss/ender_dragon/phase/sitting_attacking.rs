use super::{EnderDragonPhase, Phase};
use crate::entity::boss::ender_dragon::EnderDragonEntity;

/// Vanilla `SittingAttackingPhase`: the perched dragon roars for 2 s (the
/// client plays the growl and the mouth animation) before it breathes.
pub struct SittingAttackingPhase;

impl Phase for SittingAttackingPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::SittingAttacking
    }

    fn is_sitting_or_hovering(&self) -> bool {
        true
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        let mut state = dragon.phase_state();
        state.ticks = 0;
        state.path_target = None;
    }

    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let done = {
            let mut state = dragon.phase_state();
            let t = state.ticks;
            state.ticks += 1;
            t >= 40
        };
        if done {
            dragon.set_phase(EnderDragonPhase::SittingFlaming);
        }
    }
}
