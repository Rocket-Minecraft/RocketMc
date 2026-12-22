use super::{Controls, Goal};

use crate::entity::ai::goal::{melee_attack::MeleeAttackGoal, revenge::MobFilter};
use crate::entity::mob::Mob;

pub struct ZombieAttackGoal {
    melee_attack_goal: MeleeAttackGoal,
    gate: Option<MobFilter>,
    ticks: i32,
}

impl ZombieAttackGoal {
    #[must_use]
    pub fn new(speed: f64, pause_when_mob_idle: bool) -> Box<Self> {
        Box::new(Self {
            melee_attack_goal: MeleeAttackGoal::new(speed, pause_when_mob_idle),
            gate: None,
            ticks: 0,
        })
    }

    /// Extra condition for starting and continuing; the drowned only melee
    /// when not holding a trident, like vanilla `DrownedAttackGoal`.
    #[must_use]
    pub fn gated_by(mut self, gate: MobFilter) -> Box<Self> {
        self.gate = Some(gate);
        Box::new(self)
    }

    fn gate_ok(&self, mob: &dyn Mob) -> bool {
        self.gate.is_none_or(|gate| gate(mob))
    }
}

impl Goal for ZombieAttackGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        self.gate_ok(mob) && self.melee_attack_goal.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.gate_ok(mob) && self.melee_attack_goal.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.melee_attack_goal.start(mob);
        self.ticks = 0;
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.melee_attack_goal.stop(mob);
        mob.get_mob_entity().set_attacking(false);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.melee_attack_goal.tick(mob);
        self.ticks += 1;
        if self.ticks >= 5
            && self.melee_attack_goal.cooldown < self.melee_attack_goal.get_max_cooldown() / 2
        {
            mob.get_mob_entity().set_attacking(true);
        } else {
            mob.get_mob_entity().set_attacking(false);
        }
    }

    fn should_run_every_tick(&self) -> bool {
        self.melee_attack_goal.should_run_every_tick()
    }

    fn controls(&self) -> Controls {
        self.melee_attack_goal.controls()
    }
}
