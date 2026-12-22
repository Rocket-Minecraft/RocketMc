use std::sync::atomic::Ordering;

use rand::RngExt;
use std::sync::{Arc, Mutex, Weak};

use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_nbt::compound::NbtCompound;
use std::sync::atomic::AtomicI32;

use crate::entity::ai::control::flying_move_control::FlyingMoveControl;
use crate::entity::ai::pathfinder::{Navigator, NavigatorGoal};
use crate::entity::mob::equipment::RegionalDifficulty;
use crate::world::World;

use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::goal::{Controls, Goal};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::mob::raider;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    mob::{Mob, MobEntity},
};

const VEX_HUNTS: &[Hunt] = &[Hunt::new(3, TargetMatch::Type(&EntityType::PLAYER), true)];

pub struct VexEntity {
    pub mob_entity: MobEntity,
    /// Vanilla `Vex.owner`: the evoker that summoned it.
    owner: Mutex<Option<uuid::Uuid>>,
    /// Vanilla `Vex.lifeTicks`: randomized 33-108 s lifespan, then the vex
    /// takes 1 damage per second until it starves away.
    life_ticks: AtomicI32,
    life_started: AtomicI32,
}

/// Vanilla vex lifespan bounds: 33-108 seconds.
const LIFE_TICKS_MIN: i32 = 33 * 20;
const LIFE_TICKS_MAX: i32 = 108 * 20;

/// Vanilla `Vex.VexCopyOwnerTargetGoal`: attacks whatever the summoning evoker is attacking.
struct VexCopyOwnerTargetGoal;

impl VexCopyOwnerTargetGoal {
    fn owner_target(mob: &dyn Mob) -> Option<Arc<dyn crate::entity::EntityBase>> {
        let vex = mob.cast_any().downcast_ref::<VexEntity>()?;
        let owner_id = (*vex
            .owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))?;
        let world = mob.get_entity().world.load();
        let owner = world.get_entity_by_uuid(owner_id)?;
        let target = owner.get_mob()?.get_mob_entity().get_target()?;
        (target.get_entity().is_alive()
            && target.get_entity().entity_id != mob.get_entity().entity_id)
            .then_some(target)
    }
}

impl Goal for VexCopyOwnerTargetGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        Self::owner_target(mob).is_some()
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        false
    }

    fn start(&mut self, mob: &dyn Mob) {
        if let Some(target) = Self::owner_target(mob) {
            mob.get_mob_entity().set_target(Some(target));
        }
    }

    fn controls(&self) -> Controls {
        Controls::TARGET
    }
}

impl VexEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mut mob_entity = MobEntity::new(entity);
        // Vanilla `Vex`: flying move control + flying navigation (it phases
        // through walls by pathfinding rather than walking).
        *mob_entity
            .move_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Box::new(FlyingMoveControl::new(20, true));
        let navigator = mob_entity
            .navigator
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *navigator = Navigator::flying();
        navigator.set_can_float(false);

        let vex = Self {
            mob_entity,
            owner: Mutex::new(None),
            life_ticks: AtomicI32::new(0),
            life_started: AtomicI32::new(0),
        };
        let mob_arc = Arc::new(vex);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(4, Box::new(VexChargeAttackGoal));
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(1, raider::revenge_goal());
            target_selector.add_goal(2, Box::new(VexCopyOwnerTargetGoal));
            hunting::apply(target_selector, &mob_arc.mob_entity, VEX_HUNTS);
        };

        mob_arc
    }
}

impl VexEntity {
    /// Marks the evoker that summoned this vex.
    pub fn set_owner(&self, owner: Option<uuid::Uuid>) {
        *self
            .owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = owner;
    }
}

impl Mob for VexEntity {
    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        if let Some(owner) = *self
            .owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            nbt.put_uuid("Owner", owner);
        }
        nbt.put_int(
            "LifeTicks",
            self.life_started.load(Ordering::Relaxed) - self.life_ticks.load(Ordering::Relaxed),
        );
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.set_owner(nbt.get_uuid("Owner"));
        // Vanilla persists `LifeTicks` as elapsed ticks of the random lifespan.
        if let Some(elapsed) = nbt.get_int("LifeTicks") {
            let total = rand::random_range(LIFE_TICKS_MIN..=LIFE_TICKS_MAX);
            let elapsed = elapsed.clamp(0, total);
            self.life_started.store(total, Ordering::Relaxed);
            self.life_ticks.store(total - elapsed, Ordering::Relaxed);
        }
    }

    fn populate_default_equipment_slots(
        &self,
        _world: &Arc<World>,
        _difficulty: &RegionalDifficulty,
    ) {
        // Vanilla `Vex`: spawned holding an iron sword.
        let living = &self.mob_entity.living_entity;
        let mut equipment = living
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        equipment.put(
            &EquipmentSlot::MAIN_HAND,
            ItemStack::new(1, &Item::IRON_SWORD),
        );
    }

    fn mob_tick(&self, _caller: &dyn crate::entity::EntityBase) {
        // Vanilla `Vex.tick`: after the randomized lifespan elapses the vex
        // takes 1 damage per second ("starving away").
        let started = self.life_started.load(Ordering::Relaxed);
        if started == 0 {
            let total = rand::random_range(LIFE_TICKS_MIN..=LIFE_TICKS_MAX);
            self.life_started.store(total, Ordering::Relaxed);
            self.life_ticks.store(total, Ordering::Relaxed);
            return;
        }
        let remaining = self.life_ticks.fetch_sub(1, Ordering::Relaxed);
        if remaining <= 1 {
            let entity = &self.mob_entity.living_entity.entity;
            let caller: &dyn crate::entity::EntityBase = self;
            entity.damage(caller, 1.0, rocketmc_data::damage::DamageType::STARVE);
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }
}

/// Vanilla `Vex.VexChargeAttackGoal`: the vex dashes at its target's eyes, sets the charging flag
/// (red glowing body) and plays `vex.charge`; touching the target hurts it.
#[derive(Default)]
struct VexChargeAttackGoal;

impl VexChargeAttackGoal {
    /// Vanilla `Vex.FLAG_IS_CHARGING`.
    const FLAG_CHARGING: i8 = 1;

    fn set_charging(mob: &dyn Mob, charging: bool) {
        mob.get_entity().set_synced_data(
            rocketmc_data::tracked_data::vex::DATA_FLAGS_ID,
            if charging { Self::FLAG_CHARGING } else { 0 },
        );
    }

    fn charge_at_target(mob: &dyn Mob, target: &dyn EntityBase) {
        let entity = mob.get_entity();
        let target_entity = target.get_entity();
        let eye = target_entity.pos.load().add_raw(
            0.0,
            f64::from(target_entity.entity_dimension.load().eye_height),
            0.0,
        );
        mob.get_mob_entity()
            .steered()
            .navigator()
            .set_progress(NavigatorGoal::new(entity.pos.load(), eye, 1.0));
    }
}

impl Goal for VexChargeAttackGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        mob.is_navigator_idle()
            && mob.get_random().random_range(0..7) == 0
            && mob
                .get_entity()
                .pos
                .load()
                .squared_distance_to_vec(&target.get_entity().pos.load())
                > 4.0
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        !mob.is_navigator_idle()
            && mob
                .get_mob_entity()
                .get_target()
                .is_some_and(|target| target.get_entity().is_alive())
    }

    fn start(&mut self, mob: &dyn Mob) {
        let Some(target) = mob.get_mob_entity().get_target() else {
            return;
        };
        Self::charge_at_target(mob, &*target);
        Self::set_charging(mob, true);
        mob.play_entity_sound(rocketmc_data::sound::Sound::EntityVexCharge, 1.0, 1.0);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        Self::set_charging(mob, false);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(target) = mob.get_mob_entity().get_target() else {
            return;
        };
        let entity = mob.get_entity();
        let target_entity = target.get_entity();
        if entity
            .bounding_box
            .load()
            .intersects(&target_entity.bounding_box.load())
        {
            mob.do_hurt_target(&*target);
            Self::set_charging(mob, false);
            mob.get_mob_entity().steered().navigator().stop();
        } else if entity
            .pos
            .load()
            .squared_distance_to_vec(&target_entity.pos.load())
            < 9.0
        {
            Self::charge_at_target(mob, &*target);
        }
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}
