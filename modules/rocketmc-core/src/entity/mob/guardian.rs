use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use rocketmc_data::BlockState;
use rocketmc_data::entity::EntityType;
use rocketmc_data::tracked_data;
use rocketmc_data::{damage::DamageType, sound::Sound, sound::SoundCategory};
use rocketmc_util::Difficulty;

use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::goal::{Controls, Goal};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::custom_sound::CustomSound;
use crate::entity::living::LivingEntity;
use crate::entity::mob::equipment::RegionalDifficulty;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    mob::{Mob, MobEntity},
};
use crate::world::World;
use rocketmc_util::math::position::BlockPos;

const GUARDIAN_PREY: TargetMatch = TargetMatch::AnyOf(&[
    &EntityType::PLAYER,
    &EntityType::SQUID,
    &EntityType::GLOW_SQUID,
    &EntityType::AXOLOTL,
]);

/// Vanilla `GuardianAttackSelector`: nothing within 3 blocks.
fn outside_melee_range(hunter: &dyn Mob, target: &LivingEntity, _world: &World) -> bool {
    let hunter_pos = hunter.get_mob_entity().living_entity.entity.pos.load();
    target
        .entity
        .pos
        .load()
        .squared_distance_to_vec(&hunter_pos)
        > 9.0
}

pub const GUARDIAN_HUNTS: &[Hunt] =
    &[Hunt::new(1, GUARDIAN_PREY, true).matching(outside_melee_range)];

const GUARDIAN_CHARGE_TICKS: i32 = 40;
pub const ELDER_GUARDIAN_CHARGE_TICKS: i32 = 60;

const fn guardian_laser_sound_due(remaining_ticks: i32) -> bool {
    remaining_ticks == 1
}

const fn guardian_laser_finishes_after_tick(remaining_ticks: i32) -> bool {
    remaining_ticks <= 1
}

const fn guardian_ambient_sound(in_water: bool) -> Sound {
    if in_water {
        Sound::EntityGuardianAmbient
    } else {
        Sound::EntityGuardianAmbientLand
    }
}

const fn guardian_hurt_sound(in_water: bool) -> Sound {
    if in_water {
        Sound::EntityGuardianHurt
    } else {
        Sound::EntityGuardianHurtLand
    }
}

const fn guardian_death_sound(in_water: bool) -> Sound {
    if in_water {
        Sound::EntityGuardianDeath
    } else {
        Sound::EntityGuardianDeathLand
    }
}

const fn guardian_bedrock_hurt_sound(in_water: bool) -> &'static str {
    if in_water {
        "mob.guardian.hit"
    } else {
        "mob.guardian.land_hit"
    }
}

const fn guardian_bedrock_death_sound(in_water: bool) -> &'static str {
    if in_water {
        "mob.guardian.death"
    } else {
        "mob.guardian.land_death"
    }
}

/// Vanilla `Guardian.GuardianAttackGoal`: charges the laser (holding position
/// and tracking the target, synced via `DATA_ID_ATTACK_TARGET`/`DATA_ID_MOVING`),
/// plays the attack sound while charging, then fires: magic damage if the
/// target is still in range with line of sight. Shield blocks and blocked LOS
/// make the beam disengage harmlessly.
///
/// Wiki values: guardian 2 s charge / 15-block range, elder guardian 3 s /
/// 14 blocks; magic-type damage scaled by difficulty.
pub struct GuardianAttackGoal {
    charge_ticks: i32,
    range: f64,
    damage: (f32, f32, f32),
    attack_ticks: i32,
}

impl GuardianAttackGoal {
    #[must_use]
    pub const fn new(charge_ticks: i32, range: f64, damage: (f32, f32, f32)) -> Self {
        Self {
            charge_ticks,
            range,
            damage,
            attack_ticks: 0,
        }
    }
}

impl Goal for GuardianAttackGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        target
            .get_living_entity()
            .is_some_and(|living| !living.dead.load(Ordering::Relaxed))
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn start(&mut self, mob: &dyn Mob) {
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        self.attack_ticks = self.charge_ticks;
        // Vanilla holds position while the laser charges.
        mob_entity.steered().navigator().stop();
        entity.set_synced_data(tracked_data::guardian::DATA_ID_MOVING, false);
        if let Some(target) = mob_entity.get_target() {
            entity.set_synced_data(
                tracked_data::guardian::DATA_ID_ATTACK_TARGET,
                target.get_entity().entity_id,
            );
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        let world = entity.world.load();
        let Some(target) = mob_entity.get_target() else {
            self.attack_ticks = 0;
            return;
        };
        let target_pos = target.get_entity().pos.load();
        let pos = entity.pos.load();

        if guardian_laser_sound_due(self.attack_ticks) {
            world.play_sound_fine(
                Sound::EntityGuardianAttack,
                SoundCategory::Hostile,
                &pos,
                1.0,
                1.0,
            );
            if !entity.is_silent() {
                world.play_bedrock_level_sound("mob.guardian.attack_loop", &pos, 0);
            }
        }
        if self.attack_ticks > 0 {
            self.attack_ticks -= 1;
            if !guardian_laser_finishes_after_tick(self.attack_ticks + 1) {
                return;
            }
        }

        if target_pos.squared_distance_to_vec(&pos) <= self.range * self.range
            && target
                .get_living_entity()
                .is_some_and(|living| !living.dead.load(Ordering::Relaxed))
            && mob.has_line_of_sight(target.get_entity())
        {
            let difficulty = RegionalDifficulty::at(&world, pos).base_difficulty;
            let damage = match difficulty {
                Difficulty::Easy => self.damage.0,
                Difficulty::Hard => self.damage.2,
                _ => self.damage.1,
            };
            let caller: &dyn EntityBase = mob;
            target.damage_with_context(
                caller,
                damage,
                DamageType::INDIRECT_MAGIC,
                Some(target_pos),
                Some(caller),
                Some(caller),
            );
        }
        self.attack_ticks = self.charge_ticks;
    }

    fn stop(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        entity.set_synced_data(tracked_data::guardian::DATA_ID_MOVING, true);
        entity.set_synced_data(tracked_data::guardian::DATA_ID_ATTACK_TARGET, 0);
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK
    }
}

pub struct GuardianEntity {
    pub mob_entity: MobEntity,
}

impl GuardianEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let guardian = Self { mob_entity };
        let mob_arc = Arc::new(guardian);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(
                2,
                Box::new(GuardianAttackGoal::new(
                    GUARDIAN_CHARGE_TICKS,
                    15.0,
                    (4.0, 5.0, 7.0),
                )),
            );
            goal_selector.add_goal(4, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                5,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(6, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            hunting::apply(target_selector, &mob_arc.mob_entity, GUARDIAN_HUNTS);
        };

        mob_arc
    }
}

impl CustomSound for GuardianEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        let entity = self.get_entity();
        let is_water = entity.touching_water.load(Ordering::Relaxed);
        Some(guardian_hurt_sound(is_water))
    }

    fn death_sound(&self) -> Option<Sound> {
        let entity = self.get_entity();
        let is_water = entity.touching_water.load(Ordering::Relaxed);
        Some(guardian_death_sound(is_water))
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some(guardian_bedrock_death_sound(
            self.get_entity().touching_water.load(Ordering::Relaxed),
        ))
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some(guardian_bedrock_hurt_sound(
            self.get_entity().touching_water.load(Ordering::Relaxed),
        ))
    }
}

impl Mob for GuardianEntity {
    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(guardian_ambient_sound(
            self.get_entity().touching_water.load(Ordering::Relaxed),
        ))
    }

    fn play_ambient_sound(&self) {
        let entity = self.get_entity();
        let in_water = entity.touching_water.load(Ordering::Relaxed);
        self.make_sound(guardian_ambient_sound(in_water));
        if !entity.is_silent() {
            entity.world.load().play_bedrock_level_sound(
                if in_water {
                    "mob.guardian.ambient"
                } else {
                    "mob.guardian.land_idle"
                },
                &entity.pos.load(),
                0,
            );
        }
    }

    fn mob_get_swim_sound(&self) -> Option<Sound> {
        self.get_entity()
            .touching_water
            .load(Ordering::Relaxed)
            .then_some(Sound::EntityHostileSwim)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        let entity = self.get_entity();
        if !entity.touching_water.load(Ordering::Relaxed) && !entity.is_silent() {
            self.play_entity_sound(Sound::EntityGuardianFlop, 1.0, 1.0);
            entity.world.load().play_bedrock_level_sound(
                "mob.guardian.flop",
                &entity.pos.load(),
                0,
            );
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn on_damage(&self, _damage_type: DamageType, source: Option<&dyn EntityBase>) {
        if let Some(src) = source
            && let Some(living) = src.get_living_entity()
            && src.get_entity().entity_id != self.get_entity().entity_id
        {
            // The guardian is the source of the reflected thorns damage;
            // passing the attacker here would incorrectly attribute it to itself.
            let _ = living.damage_with_context(
                src,
                2.0,
                DamageType::THORNS,
                None,
                Some(self.get_entity() as &dyn EntityBase),
                Some(self.get_entity() as &dyn EntityBase),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ELDER_GUARDIAN_CHARGE_TICKS, GUARDIAN_CHARGE_TICKS, guardian_ambient_sound,
        guardian_bedrock_death_sound, guardian_bedrock_hurt_sound, guardian_death_sound,
        guardian_hurt_sound, guardian_laser_finishes_after_tick, guardian_laser_sound_due,
    };
    use rocketmc_data::sound::Sound;

    #[test]
    fn guardian_laser_uses_forty_tick_charge_and_final_tick_sound() {
        assert_eq!(GUARDIAN_CHARGE_TICKS, 40);
        assert!(guardian_laser_sound_due(1));
        assert!(!guardian_laser_sound_due(2));
        assert!(guardian_laser_finishes_after_tick(1));
        assert!(!guardian_laser_finishes_after_tick(2));
    }

    #[test]
    fn elder_guardian_laser_uses_sixty_tick_charge() {
        assert_eq!(ELDER_GUARDIAN_CHARGE_TICKS, 60);
    }

    #[test]
    fn guardian_water_and_land_sounds_are_selected_consistently() {
        assert_eq!(guardian_ambient_sound(true), Sound::EntityGuardianAmbient);
        assert_eq!(
            guardian_ambient_sound(false),
            Sound::EntityGuardianAmbientLand
        );
        assert_eq!(guardian_hurt_sound(true), Sound::EntityGuardianHurt);
        assert_eq!(guardian_hurt_sound(false), Sound::EntityGuardianHurtLand);
        assert_eq!(guardian_death_sound(true), Sound::EntityGuardianDeath);
        assert_eq!(guardian_death_sound(false), Sound::EntityGuardianDeathLand);
        assert_eq!(guardian_bedrock_hurt_sound(true), "mob.guardian.hit");
        assert_eq!(guardian_bedrock_hurt_sound(false), "mob.guardian.land_hit");
        assert_eq!(guardian_bedrock_death_sound(true), "mob.guardian.death");
        assert_eq!(
            guardian_bedrock_death_sound(false),
            "mob.guardian.land_death"
        );
    }
}
