use super::{EnderDragonPhase, Phase};
use crate::entity::boss::ender_dragon::EnderDragonEntity;
use rocketmc_util::math::vector3::Vector3;

/// Vanilla `TakeoffPhase`: leave the podium along a path pointing away from it,
/// then go back to the holding pattern once ten blocks away.
pub struct TakeoffPhase;

impl Phase for TakeoffPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::Takeoff
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        let mut state = dragon.phase_state();
        state.takeoff_first_tick = true;
        state.path = None;
        state.path_target = None;
    }

    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let (first_tick, has_path) = {
            let state = dragon.phase_state();
            (state.takeoff_first_tick, state.path.is_some())
        };
        if !first_tick && has_path {
            let top = dragon.podium_top();
            let top_pos = Vector3::new(
                f64::from(top.0.x) + 0.5,
                f64::from(top.0.y) + 0.5,
                f64::from(top.0.z) + 0.5,
            );
            let pos = dragon.pos();
            let d = (top_pos.x - pos.x).powi(2)
                + (top_pos.y - pos.y).powi(2)
                + (top_pos.z - pos.z).powi(2);
            if d >= 100.0 {
                dragon.set_phase(EnderDragonPhase::HoldingPattern);
            }
        } else {
            dragon.phase_state().takeoff_first_tick = false;
            update_path(dragon);
        }
    }
}

fn update_path(dragon: &EnderDragonEntity) {
    let from = dragon.nearest_node_index();
    let pos = dragon.pos();
    let top = dragon.podium_top();

    // Vanilla `getRotationVectorFromPhase`: while landing or taking off the
    // dragon is pitched up by an amount that depends on how close the podium is.
    let top_dist_sq = (f64::from(top.0.x) + 0.5 - pos.x).powi(2)
        + (f64::from(top.0.y) + 0.5 - pos.y).powi(2)
        + (f64::from(top.0.z) + 0.5 - pos.z).powi(2);
    let f = ((top_dist_sq.sqrt() as f32) / 4.0).max(1.0);
    let pitch_rad = (-(6.0 / f) * 1.5 * 5.0).to_radians();
    let yaw = dragon.mob_entity.living_entity.entity.yaw.load();
    let yaw_rad = yaw.to_radians();
    let look_x = -f64::from(yaw_rad.sin()) * f64::from(pitch_rad.cos());
    let look_z = f64::from(yaw_rad.cos()) * f64::from(pitch_rad.cos());

    let mut to =
        dragon.nearest_node_index_to(Vector3::new(-look_x * 40.0, 105.0, -look_z * 40.0)) as i32;
    if dragon.crystals_alive() > 0 {
        to = to.rem_euclid(12);
    } else {
        to -= 12;
        to &= 7;
        to += 12;
    }
    let mut path = dragon.find_path(from, to as usize, None);
    if let Some(p) = path.as_mut() {
        // Vanilla `followPath`: skip the node the dragon is at, aim at the next.
        p.next();
        let target = p.current_node().map(|node| {
            p.next();
            Vector3::new(
                node.x,
                node.y + f64::from(rand::random::<f32>() * 20.0),
                node.z,
            )
        });
        let mut state = dragon.phase_state();
        state.path_target = target;
        state.path = path;
    } else {
        dragon.phase_state().path = None;
    }
}
