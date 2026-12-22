use super::{Controls, Goal, GoalReach};
use crate::entity::EntityBase;
use crate::entity::ai::pathfinder::NavigatorGoal;
use crate::entity::mob::Mob;
use crate::entity::passive::bee::BeeEntity;

/// Vanilla `Bee.BeeEnterHiveGoal`: a bee that wants to be in its hive flies to
/// it and disappears inside, playing `block.beehive.enter`.
///
/// Vanilla navigates towards `Vec3.atBottomCenterOf(hivePos)`.
pub struct EnterHiveGoal {
    speed: f64,
    goal_control: Controls,
}

/// Vanilla enters once the bee is within reach of the hive's center.
const ENTER_DISTANCE_SQ: f64 = 2.0;

impl EnterHiveGoal {
    #[must_use]
    pub const fn new(speed: f64) -> Self {
        Self {
            speed,
            goal_control: Controls::MOVE,
        }
    }

    fn bee(mob: &dyn Mob) -> Option<&BeeEntity> {
        mob.cast_any().downcast_ref::<BeeEntity>()
    }

    fn wants_to_run(mob: &dyn Mob) -> bool {
        Self::bee(mob).is_some_and(|bee| bee.wants_to_enter_hive() && bee.get_hive_pos().is_some())
    }
}

impl Goal for EnterHiveGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        Self::wants_to_run(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        Self::wants_to_run(mob)
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(bee) = Self::bee(mob) else {
            return;
        };
        let Some(hive_pos) = bee.get_hive_pos() else {
            return;
        };

        let entity = bee.get_entity();
        let pos = entity.pos.load();
        let target = hive_pos.to_centered_f64();
        if pos.squared_distance_to_vec(&target) <= ENTER_DISTANCE_SQ {
            // Reached the hive: store the bee inside and remove the entity.
            bee.try_enter_hive(mob);
            return;
        }

        let steered = bee.get_mob_entity().steered();
        let mut navigator = steered.navigator();
        if navigator.is_idle() {
            navigator.set_progress(NavigatorGoal::new(pos, target, self.speed));
        }
    }

    fn stop(&mut self, mob: &dyn Mob) {
        mob.get_mob_entity().steered().navigator().stop();
    }

    fn controls(&self) -> Controls {
        self.goal_control
    }

    fn tick_reach(&self, _mob: &dyn Mob, _running: bool) -> Option<GoalReach> {
        Some(GoalReach {
            speed: self.speed,
            ..GoalReach::default()
        })
    }
}
