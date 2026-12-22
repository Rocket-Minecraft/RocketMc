use super::{EnderDragonPhase, Phase, follow_path};
use crate::entity::boss::ender_dragon::{DragonNode, EnderDragonEntity, Vector3Ext};
use rocketmc_util::math::vector3::Vector3;

/// Vanilla `LandingApproachPhase`: fly a path that ends above the podium, on
/// the far side from the nearest player, then hand over to [`super::LandingPhase`].
pub struct LandingApproachPhase;

impl Phase for LandingApproachPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::LandingApproach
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
            update_path(dragon);
        }
    }
}

fn update_path(dragon: &EnderDragonEntity) {
    let needs_path = dragon
        .phase_state()
        .path
        .as_ref()
        .is_none_or(super::super::DragonPath::is_finished);
    if needs_path {
        let from = dragon.nearest_node_index();
        let top = dragon.podium_top();
        let top_pos = Vector3::new(
            f64::from(top.0.x) + 0.5,
            f64::from(top.0.y) + 0.5,
            f64::from(top.0.z) + 0.5,
        );
        let player = dragon.closest_attackable_player(top_pos, None, |_| true);
        let to = player.map_or_else(
            || dragon.nearest_node_index_to(Vector3::new(40.0, f64::from(top.0.y), 0.0)),
            |player| {
                let p = player.living_entity.entity.pos.load();
                let len = p.x.hypot(p.z);
                let (nx, nz) = if len > 1e-5 {
                    (p.x / len, p.z / len)
                } else {
                    (0.0, 0.0)
                };
                dragon.nearest_node_index_to(Vector3::new(-nx * 40.0, 105.0, -nz * 40.0))
            },
        );
        let final_node =
            DragonNode::new(f64::from(top.0.x), f64::from(top.0.y), f64::from(top.0.z));
        let mut path = dragon.find_path(from, to, Some(final_node));
        if let Some(path) = path.as_mut() {
            path.next();
        }
        dragon.phase_state().path = path;
    }

    let finished = {
        let mut state = dragon.phase_state();
        follow_path(&mut state);
        state
            .path
            .as_ref()
            .is_some_and(super::super::DragonPath::is_finished)
    };
    if finished {
        dragon.set_phase(EnderDragonPhase::Landing);
    }
}
