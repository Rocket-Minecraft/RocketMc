use super::{Controls, Goal};
use crate::entity::mob::Mob;

/// Vanilla `RestrictSunGoal`: while the sun is up and the mob has no helmet, its pathfinding
/// avoids sunlit positions.
#[derive(Default)]
pub struct RestrictSunGoal;

impl RestrictSunGoal {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl Goal for RestrictSunGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        mob.get_entity().world.load().is_bright_outside()
            && super::flee_sun::has_empty_head_slot(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        mob.get_mob_entity()
            .steered()
            .navigator()
            .set_avoid_sun(true);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        mob.get_mob_entity()
            .steered()
            .navigator()
            .set_avoid_sun(false);
    }

    fn controls(&self) -> Controls {
        Controls::empty()
    }
}
