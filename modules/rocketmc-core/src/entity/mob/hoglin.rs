use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Weak};

use rand::RngExt;
use rocketmc_data::attributes::Attributes;
use rocketmc_data::entity::{EntityStatus, EntityType};
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::{Block, BlockState};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::bedrock::server::ActorEventID;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::mob::spawn::SpawnGroupData;
use crate::entity::{
    Entity, EntityBase,
    ageable::{AgeableData, AgeableMob},
    ai::goal::{
        Controls, Goal, GoalReach, active_target::ActiveTargetGoal, avoid_entity::AvoidEntityGoal,
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        melee_attack::MeleeAttackGoal, retreat_from_block::RetreatFromBlockGoal,
        revenge::RevengeGoal, swim::SwimGoal, wander_around::WanderAroundGoal,
    },
    ai::target_match::TargetMatch,
    mob::{Mob, MobEntity},
};
use crate::world::World;

/// Visible adult piglins and hoglins in the hoglin's 16 block neighborhood.
fn count_adults_nearby(mob: &dyn Mob) -> (i32, i32) {
    let entity = mob.get_entity();
    let center = entity.pos.load();
    // Keep the broad-phase box, then apply the sensor's spherical 16-block range.
    let area = entity.bounding_box.load().expand(16.0, 16.0, 16.0);
    let mut piglins = 0;
    let mut hoglins = 0;
    for other in entity.world.load().get_entities_at_box(&area) {
        let other_entity = other.get_entity();
        if other_entity.entity_id == entity.entity_id
            || !other_entity.is_alive()
            || other_entity.pos.load().squared_distance_to_vec(&center) > 256.0
            || !entity.has_line_of_sight(other_entity)
        {
            continue;
        }
        let kind = other_entity.entity_type;
        // HoglinSpecificSensor counts Piglin, not every AbstractPiglin variant:
        // Piglin Brutes do not contribute to adultPiglinCount.
        if kind == &EntityType::PIGLIN
            && other
                .cast_any()
                .downcast_ref::<crate::entity::mob::piglin::PiglinEntity>()
                .is_some_and(crate::entity::mob::piglin::PiglinEntity::is_adult)
        {
            piglins += 1;
        } else if kind == &EntityType::HOGLIN
            && other
                .cast_any()
                .downcast_ref::<HoglinEntity>()
                .is_some_and(|hoglin| !AgeableMob::is_baby(hoglin))
        {
            hoglins += 1;
        }
    }
    (piglins, hoglins)
}

/// Vanilla `HoglinAi.piglinsOutnumberHoglins`: the hoglin counts itself.
fn piglins_outnumber_hoglins(mob: &dyn Mob) -> bool {
    let (piglins, hoglins) = count_adults_nearby(mob);
    adults_outnumber_hoglins(piglins, hoglins)
}

/// Marks goal-based fleeing as the Hoglin AI's AVOID activity, allowing its
/// activity-dependent ambient sound to select the retreat sound.
struct HoglinRetreatGoal {
    inner: Box<dyn Goal>,
}

impl HoglinRetreatGoal {
    fn new(inner: Box<dyn Goal>) -> Self {
        Self { inner }
    }
}

impl Goal for HoglinRetreatGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        self.inner.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.inner.should_continue(mob)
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

    fn can_stop(&self) -> bool {
        self.inner.can_stop()
    }

    fn controls(&self) -> Controls {
        self.inner.controls()
    }

    fn tick_reach(&self, mob: &dyn Mob, running: bool) -> Option<GoalReach> {
        let mut reach = self.inner.tick_reach(mob, running)?;
        // The flee gate also counts visible adults around the hoglin, a 16-block read.
        reach.entities = reach.entities.max(16.0);
        Some(reach)
    }
}

/// Vanilla only selects retreat when adult piglins outnumber the hoglins,
/// counting this hoglin in the hoglin total.
const fn adults_outnumber_hoglins(piglins: i32, other_adult_hoglins: i32) -> bool {
    piglins > 0 && piglins > other_adult_hoglins + 1
}

const fn should_convert_to_zoglin(immune: bool, no_ai: bool, piglins_zombify: bool) -> bool {
    !immune && !no_ai && piglins_zombify
}

const fn has_reached_conversion_time(time_in_overworld: i32) -> bool {
    time_in_overworld > HoglinEntity::CONVERSION_TIME
}

const fn hoglin_activity_sound(has_target: bool, is_converting: bool, is_avoiding: bool) -> Sound {
    if has_target {
        Sound::EntityHoglinAngry
    } else if is_converting || is_avoiding {
        Sound::EntityHoglinRetreat
    } else {
        Sound::EntityHoglinAmbient
    }
}

pub struct HoglinEntity {
    pub mob_entity: MobEntity,
    pub immune_to_zombification: AtomicBool,
    pub time_in_overworld: AtomicI32,
    pub cannot_be_hunted: AtomicBool,
    pub ageable_data: AgeableData,
}

impl HoglinEntity {
    pub const CONVERSION_TIME: i32 = 300;
    pub const XP_REWARD: u32 = 5;
    pub const BABY_XP_REWARD: u32 = 3;

    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        {
            let mut attributes = mob_entity
                .living_entity
                .attributes
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(health) = attributes.get_mut(&Attributes::MAX_HEALTH.id) {
                health.base_value = 40.0;
                health.dirty.store(true, Ordering::Relaxed);
            }
            if let Some(speed) = attributes.get_mut(&Attributes::MOVEMENT_SPEED.id) {
                speed.base_value = 0.3;
                speed.dirty.store(true, Ordering::Relaxed);
            }
            if let Some(knockback_res) = attributes.get_mut(&Attributes::KNOCKBACK_RESISTANCE.id) {
                knockback_res.base_value = 0.6;
                knockback_res.dirty.store(true, Ordering::Relaxed);
            }
            if let Some(attack_kb) = attributes.get_mut(&Attributes::ATTACK_KNOCKBACK.id) {
                attack_kb.base_value = 1.0;
                attack_kb.dirty.store(true, Ordering::Relaxed);
            }
            if let Some(damage) = attributes.get_mut(&Attributes::ATTACK_DAMAGE.id) {
                damage.base_value = 6.0;
                damage.dirty.store(true, Ordering::Relaxed);
            }
        }
        mob_entity.living_entity.health.store(40.0);

        let hoglin = Self {
            mob_entity,
            immune_to_zombification: AtomicBool::new(false),
            time_in_overworld: AtomicI32::new(0),
            cannot_be_hunted: AtomicBool::new(false),
            ageable_data: AgeableData::default(),
        };
        let mob_arc = Arc::new(hoglin);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            // The two AVOID threats retain the vanilla order and share the same
            // adult-count gate. Their wrapper exposes the active AVOID behavior to
            // activity-dependent ambient sound selection.
            goal_selector.add_goal(
                2,
                Box::new(HoglinRetreatGoal::new(Box::new(
                    AvoidEntityGoal::new(TargetMatch::Type(&EntityType::PIGLIN), 15.0, 1.3, 1.3)
                        .as_long_as(piglins_outnumber_hoglins),
                ))),
            );
            goal_selector.add_goal(
                2,
                Box::new(HoglinRetreatGoal::new(Box::new(
                    AvoidEntityGoal::new(
                        TargetMatch::Type(&EntityType::PIGLIN_BRUTE),
                        15.0,
                        1.3,
                        1.3,
                    )
                    .as_long_as(piglins_outnumber_hoglins),
                ))),
            );
            // Vanilla: hoglins also retreat from warped fungus, respawn anchors,
            // and active nether portals (`RunAwayGoal` + hoglin repellent tag).
            goal_selector.add_goal(
                2,
                RetreatFromBlockGoal::new_while_fighting(
                    1.0,
                    8,
                    4,
                    &rocketmc_data::tag::Block::MINECRAFT_HOGLIN_REPELLENTS,
                    12.0,
                ),
            );
            goal_selector.add_goal(3, crate::entity::ai::goal::breed::BreedGoal::new(0.6));
            goal_selector.add_goal(4, Box::new(MeleeAttackGoal::new(1.0, true)));
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(1, Box::new(RevengeGoal::new(true)));
            target_selector.add_goal(
                2,
                ActiveTargetGoal::with_default(&mob_arc.mob_entity, &EntityType::PLAYER, true),
            );
        };

        mob_arc
    }

    pub fn is_immune_to_zombification(&self) -> bool {
        self.immune_to_zombification.load(Ordering::Relaxed)
    }

    pub fn set_immune_to_zombification(&self, immune: bool) {
        self.immune_to_zombification
            .store(immune, Ordering::Relaxed);
        self.mob_entity.living_entity.entity.set_synced_data(
            rocketmc_data::tracked_data::hoglin::DATA_IMMUNE_TO_ZOMBIFICATION,
            immune,
        );
    }

    pub fn is_converting(&self, world: &World) -> bool {
        let entity = self.get_entity();
        let piglins_zombify = world.environment_attributes().get_value_bool(
            rocketmc_data::environment_attribute::EnvironmentAttribute::GameplayPiglinsZombify,
            &entity.block_pos.load(),
        );
        should_convert_to_zoglin(
            self.is_immune_to_zombification(),
            self.mob_entity.is_no_ai(),
            piglins_zombify,
        )
    }

    /// Hoglins share the Nether Wart Block restriction, but not Piglins' extra
    /// Magma Block restriction.
    pub fn check_hoglin_spawn_rules(world: &World, pos: &BlockPos) -> bool {
        let below = pos.down();
        world.get_block_state(&below).id != Block::NETHER_WART_BLOCK.default_state.id
    }

    fn convert_to_zoglin(&self) {
        let entity = &self.mob_entity.living_entity.entity;
        let world = entity.world.load();
        let pos = entity.pos.load();

        if world.level_info.load().difficulty != rocketmc_util::Difficulty::Peaceful
            && !entity.is_silent()
        {
            world.play_sound(
                Sound::EntityHoglinConvertedToZombified,
                SoundCategory::Hostile,
                &pos,
            );
            world.play_bedrock_level_sound("mob.hoglin.converted_to_zombified", &pos, 0);
        }

        let zoglin = crate::entity::r#type::from_type(
            &EntityType::ZOGLIN,
            pos,
            &world,
            uuid::Uuid::new_v4(),
        );

        let zoglin_base = zoglin.get_entity();
        zoglin_base.set_rotation(entity.yaw.load(), entity.pitch.load());
        zoglin_base.head_yaw.store(entity.head_yaw.load());
        zoglin_base.velocity.store(entity.velocity.load());

        if let Some(living) = zoglin.get_living_entity() {
            living.set_health(self.mob_entity.living_entity.health.load());
        }

        if let Some(custom_name) = &**entity.custom_name.load() {
            zoglin_base.set_custom_name(custom_name.clone());
        }

        // Vanilla `Mob.convertTo` carries persistence, so a persistent hoglin
        // (e.g. one from a spawn egg or name tag) stays after zombifying.
        if let Some(mob) = zoglin.get_mob() {
            mob.get_mob_entity().persistence_required.store(
                self.mob_entity.persistence_required.load(Ordering::Relaxed),
                Ordering::Relaxed,
            );
        }

        // Vanilla ConversionType.SINGLE keeps the baby state.
        if self.is_baby()
            && let Some(mob) = zoglin.get_mob()
        {
            mob.spawn_as_baby();
        }

        world.spawn_entity(zoglin);
        entity.remove();
    }
}

impl AgeableMob for HoglinEntity {
    fn get_ageable_data(&self) -> &AgeableData {
        &self.ageable_data
    }

    fn age_boundary_reached(&self) {
        let damage = if self.is_baby() { 0.5 } else { 6.0 };
        self.mob_entity
            .living_entity
            .set_attribute_base(&Attributes::ATTACK_DAMAGE, damage);
    }
}

/// Vanilla hoglins are `Animal`s: crimson fungus breeds adults and grows babies.
impl crate::entity::passive::animal::Animal for HoglinEntity {
    fn is_food(&self, item_stack: &rocketmc_data::item_stack::ItemStack) -> bool {
        item_stack.item.id == rocketmc_data::item::Item::CRIMSON_FUNGUS.id
    }

    fn play_eating_sound(&self) {
        self.play_entity_sound(Sound::EntityHoglinAmbient, 1.0, 1.0);
    }
}

impl Mob for HoglinEntity {
    /// Vanilla `HoglinAi.getSoundForCurrentActivity`: `angry` while fighting, otherwise `ambient`
    /// (the data default is the retreat sound, which is wrong for a calm hoglin).
    fn get_ambient_sound(&self) -> Option<Sound> {
        let world = self.get_entity().world.load();
        let has_target = self.get_mob_entity().get_target().is_some();
        let is_converting = self.is_converting(&world);
        let is_avoiding = self
            .mob_entity
            .goals_selector
            .is_running::<HoglinRetreatGoal>();
        Some(hoglin_activity_sound(
            has_target,
            is_converting,
            is_avoiding,
        ))
    }

    /// Keep the retreat activity sound paired across editions. Java uses the
    /// entity sound enum; Bedrock requires its level-sound identifier.
    fn play_ambient_sound(&self) {
        let Some(sound) = self.get_ambient_sound() else {
            return;
        };
        self.make_sound(sound);
        if sound == Sound::EntityHoglinRetreat {
            let entity = self.get_entity();
            if !entity.is_silent() {
                entity.world.load().play_bedrock_level_sound(
                    "mob.hoglin.retreat",
                    &entity.pos.load(),
                    0,
                );
            }
        }
    }

    fn as_animal(&self) -> Option<&dyn crate::entity::passive::animal::Animal> {
        Some(self)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityHoglinStep, 0.15, 1.0);
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn finalize_spawn(
        &self,
        world: &Arc<World>,
        _reason: crate::entity::mob::spawn::EntitySpawnReason,
        group_data: Option<SpawnGroupData>,
    ) -> Option<SpawnGroupData> {
        if self.get_random().random::<f32>() < 0.2 {
            self.set_baby(true);
        }
        self.default_finalize_spawn(world, group_data)
    }

    fn should_drop_experience(&self) -> bool {
        true
    }

    fn get_base_experience_reward(&self) -> u32 {
        if self.is_baby() {
            Self::BABY_XP_REWARD
        } else {
            Self::XP_REWARD
        }
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        if self.is_immune_to_zombification() {
            nbt.put_bool("IsImmuneToZombification", true);
        }
        let time = self.time_in_overworld.load(Ordering::Relaxed);
        if time > 0 {
            nbt.put_int("TimeInOverworld", time);
        }
        if self.cannot_be_hunted.load(Ordering::Relaxed) {
            nbt.put_bool("CannotBeHunted", true);
        }
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(immune) = nbt.get_bool("IsImmuneToZombification") {
            self.set_immune_to_zombification(immune);
        }
        if let Some(time) = nbt.get_int("TimeInOverworld") {
            self.time_in_overworld.store(time, Ordering::Relaxed);
        }
        if let Some(cannot_hunt) = nbt.get_bool("CannotBeHunted") {
            self.cannot_be_hunted.store(cannot_hunt, Ordering::Relaxed);
        }
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let entity = &self.mob_entity.living_entity.entity;
        if !entity.is_alive() {
            return;
        }

        let world = entity.world.load();
        if self.is_converting(&world) {
            let time = self.time_in_overworld.fetch_add(1, Ordering::Relaxed) + 1;
            if has_reached_conversion_time(time) {
                self.convert_to_zoglin();
            }
        } else {
            self.time_in_overworld.store(0, Ordering::Relaxed);
        }
    }

    /// Vanilla `Hoglin.doHurtTarget` / `Zoglin.doHurtTarget`: the swing animation (entity event 4)
    /// and `attack` sound happen on every attack attempt, hit or not, before the damage.
    fn do_hurt_target(&self, target: &dyn EntityBase) -> bool {
        let entity = self.get_entity();
        entity.world.load().send_entity_status(
            entity,
            EntityStatus::StartAttacking,
            ActorEventID::StartAttacking,
        );
        self.make_sound(Sound::EntityHoglinAttack);
        let base = self
            .get_mob_entity()
            .living_entity
            .get_attribute_value(&Attributes::ATTACK_DAMAGE) as f32;
        let damage = crate::entity::mob::hoglin::hoglin_attack_damage(base, self.is_baby());
        self.get_mob_entity()
            .try_attack_with_damage(entity, target, damage)
    }

    fn on_attack(&self, target: &dyn EntityBase) {
        // Vanilla HoglinBase.hurtAndThrowTarget: babies don't throw.
        if self.is_baby() {
            return;
        }
        throw_target(&self.mob_entity.living_entity.entity, target);
    }
}

/// Vanilla `HoglinBase.throwTarget`, shared with zoglins.
pub fn throw_target(attacker: &Entity, target: &dyn EntityBase) {
    let my_pos = attacker.pos.load();
    let target_pos = target.get_entity().pos.load();
    let dx = target_pos.x - my_pos.x;
    let dz = target_pos.z - my_pos.z;
    let dist = dx.hypot(dz).max(0.001);
    let vel = target.get_entity().velocity.load();
    target.get_entity().velocity.store(Vector3::new(
        vel.x + (dx / dist) * 0.5,
        0.5,
        vel.z + (dz / dist) * 0.5,
    ));
}

/// Vanilla `HoglinBase.hurtAndThrowTarget` damage roll: adults deal `damage / 2 + nextInt((int) damage)`
/// (the attribute is 6, so 3 to 8), babies and zero-damage attackers deal the plain attribute value.
#[must_use]
pub fn hoglin_attack_damage(base: f32, is_baby: bool) -> f32 {
    if !is_baby && base as i32 > 0 {
        base / 2.0 + rand::random_range(0..(base as i32)) as f32
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::{
        adults_outnumber_hoglins, has_reached_conversion_time, hoglin_activity_sound,
        hoglin_attack_damage, should_convert_to_zoglin,
    };

    #[test]
    fn adult_hoglin_and_zoglin_attack_damage_uses_vanilla_six_damage_range() {
        for _ in 0..512 {
            let damage = hoglin_attack_damage(6.0, false);
            assert!((3.0..=8.0).contains(&damage));
        }
    }

    #[test]
    fn baby_hoglin_and_zoglin_attack_damage_is_the_base_attribute() {
        assert_eq!(hoglin_attack_damage(0.5, true), 0.5);
        assert_eq!(hoglin_attack_damage(6.0, true), 6.0);
    }

    #[test]
    fn adult_hoglin_attack_damage_with_zero_base_stays_zero() {
        assert_eq!(hoglin_attack_damage(0.0, false), 0.0);
    }

    #[test]
    fn retreat_requires_piglins_to_outnumber_the_adult_hoglin_group() {
        assert!(!adults_outnumber_hoglins(0, 0));
        assert!(!adults_outnumber_hoglins(1, 0));
        assert!(adults_outnumber_hoglins(2, 0));
        assert!(!adults_outnumber_hoglins(2, 1));
        assert!(adults_outnumber_hoglins(3, 1));
    }

    #[test]
    fn avoid_activity_and_conversion_select_the_retreat_sound() {
        assert_eq!(
            hoglin_activity_sound(false, false, true),
            rocketmc_data::sound::Sound::EntityHoglinRetreat
        );
        assert_eq!(
            hoglin_activity_sound(false, true, false),
            rocketmc_data::sound::Sound::EntityHoglinRetreat
        );
        assert_eq!(
            hoglin_activity_sound(false, false, false),
            rocketmc_data::sound::Sound::EntityHoglinAmbient
        );
        assert_eq!(
            hoglin_activity_sound(true, false, true),
            rocketmc_data::sound::Sound::EntityHoglinAngry
        );
    }

    #[test]
    fn hoglin_conversion_starts_after_three_hundred_overworld_ticks() {
        assert!(!has_reached_conversion_time(0));
        assert!(!has_reached_conversion_time(299));
        assert!(!has_reached_conversion_time(300));
        assert!(has_reached_conversion_time(301));
    }

    #[test]
    fn conversion_requires_zombification_environment_and_enabled_ai() {
        assert!(should_convert_to_zoglin(false, false, true));
        assert!(!should_convert_to_zoglin(true, false, true));
        assert!(!should_convert_to_zoglin(false, true, true));
        assert!(!should_convert_to_zoglin(false, false, false));
    }
}
