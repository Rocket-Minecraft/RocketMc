use super::{Mob, MobEntity, MobMetadata};
use crate::entity::ai::goal::break_door::BreakDoorGoal;
use crate::entity::ai::goal::destroy_egg::DestroyEggGoal;
use crate::entity::ai::goal::look_around::RandomLookAroundGoal;
use crate::entity::ai::goal::revenge::RevengeGoal;
use crate::entity::ai::goal::swim::SwimGoal;
use crate::entity::ai::goal::wander_around::WanderAroundGoal;
use crate::entity::ai::goal::zombie_attack::ZombieAttackGoal;
use crate::entity::mob::equipment::RegionalDifficulty;
use crate::entity::r#type::{check_spawn_rules, from_type};
use crate::entity::{
    Entity, EntityBase,
    ai::behavior::hunting::{self, Hunt},
    ai::goal::look_at_entity::LookAtEntityGoal,
    ai::target_match::TargetMatch,
};
use crate::plugin::api::events::entity::entity_target::TargetReason;
use crate::world::World;
use rocketmc_data::attributes::Attributes;
use rocketmc_data::damage::DamageType;
use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::Sound;
use rocketmc_data::sound::SoundCategory;
use rocketmc_data::tag::Taggable;
use rocketmc_data::tracked_data;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::Difficulty;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Weak};

pub mod drowned;
pub mod husk;
#[allow(clippy::module_inception)]
pub mod zombie;
pub mod zombie_villager;

const ZOMBIE_HUNTS: &[Hunt] = &[
    Hunt::new(2, TargetMatch::Type(&EntityType::PLAYER), true),
    Hunt::new(3, TargetMatch::VILLAGER_LIKE, false),
    Hunt::new(3, TargetMatch::Type(&EntityType::IRON_GOLEM), true),
    hunting::baby_turtles(5, true),
];

pub struct ZombieEntityBase {
    pub mob_entity: MobEntity,
    pub can_break_doors: AtomicBool,
    pub is_baby: AtomicBool,
    /// Vanilla `Zombie.inWaterTime`: ticks spent with the head underwater,
    /// counting towards the conversion trigger.
    pub in_water_time: AtomicI32,
    /// Vanilla `Zombie.conversionTime`: ticks left of the shaking conversion,
    /// `-1` while not converting.
    pub drowned_conversion_time: AtomicI32,
}

impl ZombieEntityBase {
    /// A zombie converts after 30 seconds with the head submerged (600 ticks).
    pub const WATER_CONVERSION_TRIGGER_TICKS: i32 = 600;
    /// The shaking phase before the transformation completes: 15 seconds.
    pub const CONVERSION_TICKS: i32 = 300;

    pub fn new(entity: Entity) -> Arc<Self> {
        Self::with_can_break_doors(entity, false)
    }

    pub fn with_can_break_doors(entity: Entity, can_break_doors: bool) -> Arc<Self> {
        Self::with_targets(entity, can_break_doors, Self::revenge_goal(), ZOMBIE_HUNTS)
    }

    /// Vanilla `HurtByTargetGoal(this).setAlertOthers(ZombifiedPiglin.class)`.
    #[must_use]
    pub fn revenge_goal() -> RevengeGoal {
        RevengeGoal::new(true)
            .alerting_others_except(|entity_type| entity_type == &EntityType::ZOMBIFIED_PIGLIN)
    }

    /// For subclasses that replace the target goals, like the drowned.
    pub fn with_targets(
        entity: Entity,
        can_break_doors: bool,
        revenge: RevengeGoal,
        hunts: &[Hunt],
    ) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let zombie = Self {
            mob_entity,
            can_break_doors: AtomicBool::new(can_break_doors),
            is_baby: AtomicBool::new(false),
            in_water_time: AtomicI32::new(0),
            drowned_conversion_time: AtomicI32::new(-1),
        };
        let mob_arc = Arc::new(zombie);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;
            let target_selector = &mob_arc.mob_entity.target_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            if can_break_doors {
                goal_selector.add_goal(1, Box::new(BreakDoorGoal::default()));
            }
            goal_selector.add_goal(2, ZombieAttackGoal::new(1.0, false));
            goal_selector.add_goal(4, DestroyEggGoal::new(1.0, 3));
            goal_selector.add_goal(7, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                8,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(8, Box::new(RandomLookAroundGoal::default()));

            target_selector.add_goal(1, Box::new(revenge));
            hunting::apply(target_selector, &mob_arc.mob_entity, hunts);
        };

        mob_arc
    }

    #[must_use]
    pub fn can_break_doors(&self) -> bool {
        self.can_break_doors.load(Ordering::Relaxed)
    }

    pub fn set_can_break_doors(&self, can_break_doors: bool, mob: &dyn Mob) {
        if self
            .can_break_doors
            .swap(can_break_doors, Ordering::Relaxed)
            != can_break_doors
        {
            if can_break_doors {
                self.mob_entity
                    .goals_selector
                    .add_goal(1, Box::new(BreakDoorGoal::default()));
            } else {
                self.mob_entity
                    .goals_selector
                    .remove_goal::<BreakDoorGoal>(mob);
            }
        }
    }
}

impl ZombieEntityBase {
    /// Vanilla `Zombie.setBaby`: the baby state is only the synced flag, it never ages up.
    /// Baby zombies also get the `minecraft:baby` +50% (`ADD_MULTIPLIED_BASE`) speed modifier.
    pub fn set_baby(&self, baby: bool) {
        self.mob_entity.set_baby_flag(
            &self.is_baby,
            rocketmc_data::tracked_data::zombie::BABY,
            baby,
        );

        let living = &self.mob_entity.living_entity;
        living.update_attribute(
            &rocketmc_data::attributes::Attributes::MOVEMENT_SPEED,
            |speed| {
                speed.remove_modifier("minecraft:baby");
                if baby {
                    speed.add_or_replace_modifier(crate::entity::attributes::Modifier {
                        id: "minecraft:baby".to_string(),
                        amount: 0.5,
                        operation: crate::entity::attributes::ModifierOperation::MultiplyBase,
                    });
                }
            },
        );
        crate::entity::attributes::send_attribute_updates_for_living(
            living,
            vec![rocketmc_data::attributes::Attributes::MOVEMENT_SPEED],
        );
    }

    #[must_use]
    pub fn is_baby(&self) -> bool {
        self.is_baby.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn can_hold_item(&self, stack: &ItemStack) -> bool {
        !(stack
            .item
            .has_tag(&rocketmc_data::tag::Item::MINECRAFT_EGGS)
            && self.is_baby()
            && self.mob_entity.living_entity.entity.has_vehicle())
    }

    /// Vanilla `Zombie.tick` in-water conversion, shared by the zombie and the
    /// husk: 600 ticks with the head submerged start a 300-tick shaking
    /// conversion into `target`.
    ///
    /// `NoAI` zombies do not convert: vanilla drives the timers from the AI step.
    ///
    /// Returns the replacement mob when a conversion just completed.
    pub fn tick_water_conversion(
        &self,
        mob: &dyn Mob,
        target: &'static EntityType,
    ) -> Option<Arc<dyn EntityBase>> {
        let entity = &self.mob_entity.living_entity.entity;
        if !entity.is_alive() || self.mob_entity.is_no_ai() {
            return None;
        }

        if self.drowned_conversion_time.load(Ordering::Relaxed) >= 0 {
            let remaining = self.drowned_conversion_time.fetch_sub(1, Ordering::Relaxed);
            if remaining <= 0 {
                self.drowned_conversion_time.store(-1, Ordering::Relaxed);
                entity.set_synced_data(tracked_data::zombie::DATA_DROWNED_CONVERSION_ID, false);
                return self.finish_water_conversion(mob, target);
            }
            return None;
        }

        if entity.is_under_water() {
            let in_water_time = self.in_water_time.fetch_add(1, Ordering::Relaxed) + 1;
            if in_water_time >= Self::WATER_CONVERSION_TRIGGER_TICKS {
                self.in_water_time.store(0, Ordering::Relaxed);
                self.drowned_conversion_time
                    .store(Self::CONVERSION_TICKS, Ordering::Relaxed);
                // The tracked flag drives the client-side shaking animation.
                entity.set_synced_data(tracked_data::zombie::DATA_DROWNED_CONVERSION_ID, true);
            }
        } else {
            self.in_water_time.store(0, Ordering::Relaxed);
        }
        None
    }

    /// Vanilla `Zombie.finishConversion`: replace the zombie with the target
    /// mob at full health, keeping equipment, and play the conversion sound.
    fn finish_water_conversion(
        &self,
        mob: &dyn Mob,
        target: &'static EntityType,
    ) -> Option<Arc<dyn EntityBase>> {
        let entity = &self.mob_entity.living_entity.entity;
        let world = entity.world.load_full();
        let position = entity.pos.load();
        let is_silent = entity.is_silent();

        let sound = if entity.entity_type == &EntityType::HUSK {
            Sound::EntityHuskConvertedToZombie
        } else {
            Sound::EntityZombieConvertedToDrowned
        };

        let converted = crate::entity::mob::conversion::convert_to(
            mob,
            target,
            crate::entity::mob::conversion::ConversionParams::single(true, true),
            |to| {
                // The converted mob appears with full health, even when the
                // original was damaged.
                if let Some(living) = to.get_living_entity() {
                    living.set_health(living.get_max_health());
                }
            },
        );

        if converted.is_some() && !is_silent {
            world.play_sound_fine(sound, SoundCategory::Hostile, &position, 1.0, 1.0);
        }
        converted
    }
}

pub fn wants_to_pick_up<M: Mob + ?Sized>(mob: &M, stack: &ItemStack) -> bool {
    stack.item.id != Item::GLOW_INK_SAC.id && mob.can_hold_item(stack)
}

// Vanilla `Zombie.getBaseExperienceReward`: babies give 2.5x experience (see `zombie_xp_reward`).
impl Mob for ZombieEntityBase {
    fn xp_reward(&self) -> u32 {
        zombie_xp_reward(
            self.mob_entity
                .living_entity
                .entity
                .entity_type
                .experience_reward,
            self.is_baby(),
        )
    }

    fn mob_metadata(&self) -> Option<MobMetadata> {
        self.is_baby().then(|| MobMetadata::new().baby(true))
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn spawn_as_baby(&self) -> bool {
        self.set_baby(true);
        true
    }

    fn populate_default_equipment_slots(
        &self,
        _world: &Arc<World>,
        difficulty: &RegionalDifficulty,
    ) {
        // Default armor slots (super.populateDefaultEquipmentSlots)
        if rand::random::<f32>()
            < MobEntity::MAX_WEARING_ARMOR_CHANCE * difficulty.special_multiplier
        {
            let mut armor_type = rand::random_range(0..3);
            for _ in 1..=3 {
                if rand::random::<f32>() < MobEntity::WEARING_ARMOR_UPGRADE_MATERIAL_CHANCE {
                    armor_type += 1;
                }
            }

            let partial_chance = if difficulty.base_difficulty == Difficulty::Hard {
                0.1f32
            } else {
                0.25f32
            };

            let living = &self.mob_entity.living_entity;
            let mut equipment = living
                .entity_equipment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut first = true;

            for slot in &MobEntity::EQUIPMENT_POPULATION_ORDER {
                let current = equipment.get(slot);
                if !first && rand::random::<f32>() < partial_chance {
                    break;
                }
                first = false;
                if current.is_empty()
                    && let Some(item) = MobEntity::get_equipment_for_slot(slot, armor_type)
                {
                    equipment.put(slot, ItemStack::new(1, item));
                }
            }
        }

        let weapon_chance = if difficulty.base_difficulty == Difficulty::Hard {
            0.05f32
        } else {
            0.01f32
        };
        if rand::random::<f32>() < weapon_chance {
            let r = rand::random_range(0..6);
            let weapon_item = match r {
                0 => &Item::IRON_SWORD,
                1 => &Item::IRON_SPEAR,
                _ => &Item::IRON_SHOVEL,
            };
            let living = &self.mob_entity.living_entity;
            let mut equipment = living
                .entity_equipment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            equipment.put(&EquipmentSlot::MAIN_HAND, ItemStack::new(1, weapon_item));
        }
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        // Vanilla Zombie.addAdditionalSaveData; shared by every zombie-family mob.
        nbt.put_bool("IsBaby", self.is_baby());
        if self.can_break_doors() {
            nbt.put_bool("CanBreakDoors", true);
        }
        let conversion_time = self.drowned_conversion_time.load(Ordering::Relaxed);
        nbt.put_int(
            "DrownedConversionTime",
            if conversion_time >= 0 {
                conversion_time
            } else {
                -1
            },
        );
        nbt.put_int("InWaterTime", self.in_water_time.load(Ordering::Relaxed));
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.set_baby(nbt.get_bool("IsBaby").unwrap_or(false));
        if let Some(can_break_doors) = nbt.get_bool("CanBreakDoors") {
            self.set_can_break_doors(can_break_doors, self);
        }
        if let Some(conversion_time) = nbt.get_int("DrownedConversionTime")
            && conversion_time >= 0
        {
            self.drowned_conversion_time
                .store(conversion_time, Ordering::Relaxed);
            if conversion_time > 0 {
                self.get_entity()
                    .set_synced_data(tracked_data::zombie::DATA_DROWNED_CONVERSION_ID, true);
            }
        }
        if let Some(in_water_time) = nbt.get_int("InWaterTime") {
            self.in_water_time
                .store(in_water_time.max(0), Ordering::Relaxed);
        }
    }

    fn finalize_spawn(
        &self,
        world: &Arc<World>,
        _reason: crate::entity::mob::spawn::EntitySpawnReason,
        group_data: Option<crate::entity::mob::spawn::SpawnGroupData>,
    ) -> Option<crate::entity::mob::spawn::SpawnGroupData> {
        let result = self.default_finalize_spawn(world, group_data);
        // Vanilla `Zombie.finalizeSpawn`: a 5% leader roll that boosts the
        // spawn-reinforcements attribute to 0.5-0.75, letting the leader
        // summon reinforcements when damaged.
        if rand::random::<f32>() < 0.05 {
            let bonus = rand::random::<f64>().mul_add(0.25, 0.5);
            let living = &self.mob_entity.living_entity;
            let current = living.get_attribute_value(&Attributes::SPAWN_REINFORCEMENTS);
            living.set_attribute_base(&Attributes::SPAWN_REINFORCEMENTS, current + bonus);
        }
        result
    }

    fn post_damage_with_context(
        &self,
        _damage_type: DamageType,
        source: Option<&dyn EntityBase>,
        _cause: Option<&dyn EntityBase>,
    ) {
        // Vanilla zombie reinforcements (Java, hard difficulty only): when a
        // zombie-family mob is hurt by a living attacker, roll the
        // SPAWN_REINFORCEMENTS attribute and summon another zombie.
        let Some(attacker) = source.filter(|attacker| attacker.get_living_entity().is_some())
        else {
            return;
        };
        let entity = &self.mob_entity.living_entity.entity;
        if !entity.is_alive() {
            return;
        }
        let world = entity.world.load_full();
        if world.level_info.load().difficulty != Difficulty::Hard {
            return;
        }
        let chance = self
            .mob_entity
            .living_entity
            .get_attribute_value(&Attributes::SPAWN_REINFORCEMENTS);
        if chance <= 0.0 || rand::random::<f64>() >= chance {
            return;
        }
        self.spawn_reinforcement(&world, attacker);
    }
}

/// Baby zombies are worth two and a half times the experience.
#[must_use]
pub fn zombie_xp_reward(xp_reward: u32, is_baby: bool) -> u32 {
    if is_baby {
        (f64::from(xp_reward) * 2.5) as u32
    } else {
        xp_reward
    }
}

impl ZombieEntityBase {
    /// Vanilla `Zombie.spawnReinforcements`: summon another zombie 7-40
    /// blocks away that immediately targets the attacker. The summoned
    /// zombie inherits the caller's reinforcement chance plus 0-0.1, which
    /// is what makes leader-driven hordes snowball on hard difficulty.
    fn spawn_reinforcement(&self, world: &Arc<World>, attacker: &dyn EntityBase) {
        use crate::entity::mob::spawn::{self, EntitySpawnReason};

        let Some(attacker_arc) = world.get_entity_by_id(attacker.get_entity().entity_id) else {
            return;
        };

        // Vanilla `Mth.nextInt(random, 7, 40) * randomUpDownInclusive(random)`:
        // each axis is either untouched or displaced by 7-40 blocks.
        fn axis_offset() -> i32 {
            let direction = rand::random_range(-1..=1);
            if direction == 0 {
                0
            } else {
                direction * rand::random_range(7..=40)
            }
        }

        let entity = &self.mob_entity.living_entity.entity;
        let pos = entity.pos.load();
        let base = BlockPos::containing_vec(pos);

        for _ in 0..50 {
            let candidate = BlockPos(Vector3::new(
                base.0.x + axis_offset(),
                base.0.y + axis_offset(),
                base.0.z + axis_offset(),
            ));
            if !check_spawn_rules(
                &EntityType::ZOMBIE,
                world,
                &candidate,
                false,
                EntitySpawnReason::Reinforcement,
            ) {
                continue;
            }

            let summoned = from_type(
                &EntityType::ZOMBIE,
                Vector3::new(
                    f64::from(candidate.0.x),
                    f64::from(candidate.0.y),
                    f64::from(candidate.0.z),
                ),
                world,
                uuid::Uuid::new_v4(),
            );
            summoned
                .get_entity()
                .set_rotation(rand::random::<f32>() * 360.0, 0.0);
            spawn::finalize_spawn(&summoned, world, EntitySpawnReason::Reinforcement, None);

            let parent_chance = self
                .mob_entity
                .living_entity
                .get_attribute_value(&Attributes::SPAWN_REINFORCEMENTS);
            if let Some(summoned_living) = summoned.get_living_entity() {
                summoned_living.set_attribute_base(
                    &Attributes::SPAWN_REINFORCEMENTS,
                    parent_chance.clamp(0.0, 1.0) + rand::random::<f64>() * 0.1,
                );
            }
            if let Some(summoned_mob) = summoned.get_mob() {
                summoned_mob
                    .set_mob_target(Some(attacker_arc), TargetReason::TargetAttackedNearbyEntity);
            }

            world.spawn_entity(summoned);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::ai::test_support::world;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn spawn_husk(world: &Arc<World>) -> Arc<super::husk::HuskEntity> {
        super::husk::HuskEntity::new(Entity::new(
            world.clone(),
            Vector3::new(0.0, 64.0, 0.0),
            &EntityType::HUSK,
        ))
    }

    fn spawn_zombie(world: &Arc<World>) -> Arc<super::zombie::ZombieEntity> {
        super::zombie::ZombieEntity::new(Entity::new(
            world.clone(),
            Vector3::new(0.0, 64.0, 0.0),
            &EntityType::ZOMBIE,
        ))
    }

    #[tokio::test]
    async fn zombie_converts_to_drowned_after_the_shaking_phase() -> TestResult {
        let folder = tempfile::tempdir()?;
        let world = world(&folder);
        let zombie = spawn_zombie(&world);
        zombie.get_mob_entity().living_entity.set_health(20.0);

        // Jump straight into the shaking phase and run out the last tick.
        zombie
            .base()
            .drowned_conversion_time
            .store(1, Ordering::Relaxed);
        let _ = zombie
            .base()
            .tick_water_conversion(&*zombie, &EntityType::DROWNED);
        let converted = zombie
            .base()
            .tick_water_conversion(&*zombie, &EntityType::DROWNED);
        world.level.shutdown().await;

        assert!(zombie.get_entity().is_removed());
        assert!(
            converted.is_some_and(|entity| entity.get_entity().entity_type == &EntityType::DROWNED)
        );
        Ok(())
    }

    #[tokio::test]
    async fn husk_converts_to_zombie_underwater() -> TestResult {
        let folder = tempfile::tempdir()?;
        let world = world(&folder);
        let husk = spawn_husk(&world);
        husk.get_mob_entity().living_entity.set_health(20.0);

        husk.base()
            .drowned_conversion_time
            .store(1, Ordering::Relaxed);
        let _ = husk
            .base()
            .tick_water_conversion(&*husk, &EntityType::ZOMBIE);
        let converted = husk
            .base()
            .tick_water_conversion(&*husk, &EntityType::ZOMBIE);
        world.level.shutdown().await;

        assert!(husk.get_entity().is_removed());
        assert!(
            converted.is_some_and(|entity| entity.get_entity().entity_type == &EntityType::ZOMBIE)
        );
        Ok(())
    }

    #[tokio::test]
    async fn noai_zombies_do_not_convert() -> TestResult {
        let folder = tempfile::tempdir()?;
        let world = world(&folder);
        let zombie = spawn_zombie(&world);
        zombie.get_mob_entity().living_entity.set_health(20.0);
        zombie.get_mob_entity().set_no_ai(true);

        zombie
            .base()
            .drowned_conversion_time
            .store(1, Ordering::Relaxed);
        zombie.mob_tick(&*zombie);
        zombie.mob_tick(&*zombie);

        world.level.shutdown().await;
        assert!(!zombie.get_entity().is_removed());
        Ok(())
    }
}
