use super::{Controls, Goal};
use crate::entity::ai::goal::revenge::MobFilter;
use crate::entity::ai::pathfinder::NavigatorGoal;
use crate::entity::ai::util::default_random_pos;
use crate::entity::mob::Mob;
use rocketmc_util::math::vector3::Vector3;

pub struct MoveTowardsRestrictionGoal {
    goal_control: Controls,
    speed_modifier: f64,
    wanted_x: f64,
    wanted_y: f64,
    wanted_z: f64,
    gate: Option<MobFilter>,
}

impl MoveTowardsRestrictionGoal {
    #[must_use]
    pub const fn new(speed_modifier: f64) -> Self {
        Self {
            goal_control: Controls::MOVE,
            speed_modifier,
            wanted_x: 0.0,
            wanted_y: 0.0,
            wanted_z: 0.0,
            gate: None,
        }
    }

    /// Optional condition for starting and continuing the restriction goal.
    #[must_use]
    pub const fn gated_by(mut self, gate: MobFilter) -> Self {
        self.gate = Some(gate);
        self
    }
}

impl Goal for MoveTowardsRestrictionGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if self.gate.is_some_and(|gate| !gate(mob)) {
            return false;
        }
        let mob_entity = mob.get_mob_entity();
        let block_pos = mob.get_entity().block_pos.load();

        if mob_entity.is_in_position_target_range_pos(&block_pos) {
            return false;
        }

        let home = mob_entity.position_target.load();
        let home_center = Vector3::new(
            f64::from(home.0.x) + 0.5,
            f64::from(home.0.y),
            f64::from(home.0.z) + 0.5,
        );
        let Some(pos) = default_random_pos::get_pos_towards(
            mob,
            16,
            7,
            home_center,
            std::f64::consts::FRAC_PI_2,
        ) else {
            return false;
        };

        self.wanted_x = pos.x;
        self.wanted_y = pos.y;
        self.wanted_z = pos.z;
        true
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.gate.is_none_or(|gate| gate(mob)) && !mob.is_navigator_idle()
    }

    fn start(&mut self, mob: &dyn Mob) {
        let mob_pos = mob.get_entity().pos.load();
        let steered = mob.get_mob_entity().steered();
        let mut navigator = steered.navigator();
        navigator.set_progress(NavigatorGoal::new(
            mob_pos,
            Vector3::new(self.wanted_x, self.wanted_y, self.wanted_z),
            self.speed_modifier,
        ));
    }

    fn controls(&self) -> Controls {
        self.goal_control
    }
}
