use super::{EnderDragonPhase, Phase, follow_path, strafe_player};
use crate::entity::boss::ender_dragon::{EnderDragonEntity, Vector3Ext};
use rocketmc_util::math::vector3::Vector3;

/// Vanilla `HoldingPatternPhase`: circle the arena along the node graph. Every
/// time the dragon finishes a path it may decide to perch on the podium or to
/// strafe a player.
pub struct HoldingPatternPhase;

impl Phase for HoldingPatternPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::HoldingPattern
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        let mut state = dragon.phase_state();
        state.path = None;
        state.path_target = None;
    }

    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let target = dragon.phase_state().path_target;
        let dist_sq = target.map_or(0.0, |t| t.distance_squared(dragon.pos()));
        if !(100.0..=22500.0).contains(&dist_sq)
            || dragon.horizontal_collision()
            || dragon.vertical_collision()
        {
            find_new_target(dragon);
        }
    }
}

#[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
fn find_new_target(dragon: &EnderDragonEntity) {
    let path_finished = dragon
        .phase_state()
        .path
        .as_ref()
        .is_some_and(super::super::DragonPath::is_finished);

    if path_finished {
        let top = dragon.podium_top();
        let crystals = dragon.crystals_alive();

        // The fewer crystals are left, the more often the dragon perches
        // (1 in crystals + 3 each time it finishes a path).
        if rand::random_range(0..crystals + 3) == 0 {
            dragon.set_phase(EnderDragonPhase::LandingApproach);
            return;
        }

        let centre = Vector3::new(
            f64::from(top.0.x) + 0.5,
            f64::from(top.0.y) + 0.5,
            f64::from(top.0.z) + 0.5,
        );
        let player = dragon.closest_attackable_player(centre, None, |_| true);
        let mut d = 64.0f64;
        if let Some(player) = &player {
            d = centre.distance_squared(player.living_entity.entity.pos.load()) / 512.0;
        }
        if let Some(player) = player
            && (rand::random_range(0..(d.abs() as i32).saturating_add(2)) == 0
                || rand::random_range(0..crystals + 2) == 0)
        {
            dragon.set_phase(EnderDragonPhase::StrafePlayer);
            strafe_player::set_target(dragon, &player);
            return;
        }
    }

    let needs_path = dragon
        .phase_state()
        .path
        .as_ref()
        .is_none_or(super::super::DragonPath::is_finished);
    if needs_path {
        let from = dragon.nearest_node_index();
        let mut to = from as i32;
        {
            let mut state = dragon.phase_state();
            if rand::random_range(0..8) == 0 {
                state.holding_clockwise = !state.holding_clockwise;
                to += 6;
            }
            if state.holding_clockwise {
                to += 1;
            } else {
                to -= 1;
            }
        }
        if dragon.crystals_alive() > 0 {
            to = to.rem_euclid(12);
        } else {
            to -= 12;
            to &= 7;
            to += 12;
        }
        let mut path = dragon.find_path(from, to as usize, None);
        if let Some(path) = path.as_mut() {
            path.next();
        }
        dragon.phase_state().path = path;
    }

    follow_path(&mut dragon.phase_state());
}
