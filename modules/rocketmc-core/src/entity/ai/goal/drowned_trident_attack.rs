use std::sync::Weak;

use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::item::Item;

use crate::entity::ai::goal::ranged_attack::RangedAttackGoal;
use crate::entity::ai::goal::{Controls, Goal};
use crate::entity::mob::{Mob, RangedAttackMob};

/// Vanilla `DrownedTridentAttackGoal`: the generic ranged attack, but only
/// while the drowned holds a trident (vanilla `RangedAttackGoal(this, 1.0,
/// 40, 10.0F)` gated on `isHolding(Items.TRIDENT)`).
pub struct DrownedTridentAttackGoal {
    inner: RangedAttackGoal,
}

impl DrownedTridentAttackGoal {
    #[must_use]
    pub fn new(drowned: Weak<dyn RangedAttackMob>) -> Self {
        Self {
            inner: RangedAttackGoal::new(drowned, 1.0, 40, 10.0),
        }
    }

    /// Vanilla `isHolding(Items.TRIDENT)`.
    pub fn is_holding_trident(mob: &dyn Mob) -> bool {
        mob.get_mob_entity()
            .living_entity
            .entity_equipment
            .try_lock()
            .is_ok_and(|equipment| {
                equipment.get(&EquipmentSlot::MAIN_HAND).item.id == Item::TRIDENT.id
            })
    }
}

impl Goal for DrownedTridentAttackGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        Self::is_holding_trident(mob) && self.inner.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        Self::is_holding_trident(mob) && self.inner.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.inner.start(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.inner.stop(mob);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.inner.tick(mob);
    }

    fn should_run_every_tick(&self) -> bool {
        self.inner.should_run_every_tick()
    }

    fn controls(&self) -> Controls {
        self.inner.controls()
    }
}
