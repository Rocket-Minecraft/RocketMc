use rocketmc_data::tag::Taggable;
use std::sync::{
    Arc, Weak,
    atomic::{AtomicI32, Ordering},
};

use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_util::Difficulty;

use crate::entity::{
    Entity, EntityBase,
    ai::behavior::fleeing::{self, Flee},
    ai::behavior::hunting::{self, Hunt},
    ai::goal::{
        bow_attack::BowAttackGoal, flee_sun::FleeSunGoal, look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal, melee_attack::MeleeAttackGoal,
        restrict_sun::RestrictSunGoal, revenge::RevengeGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    ai::target_match::TargetMatch,
    mob::{Mob, MobEntity, equipment::RegionalDifficulty},
};
use crate::world::World;

/// Vanilla `Arrow.addEffect`: turns the arrow into a tipped arrow that applies `effect_id` for
/// `duration` ticks. Arrows scale potion durations down on hit, as in vanilla.
pub(crate) fn tip_arrow(
    arrow: crate::entity::projectile::arrow::ArrowEntity,
    effect_id: &'static str,
    duration: i32,
) -> crate::entity::projectile::arrow::ArrowEntity {
    use rocketmc_data::data_component_impl::{PotionContentsImpl, StatusEffectInstance};

    let mut stack =
        rocketmc_data::item_stack::ItemStack::new(1, &rocketmc_data::item::Item::TIPPED_ARROW);
    stack.set_data_component(PotionContentsImpl {
        potion_id: None,
        custom_color: None,
        custom_effects: vec![StatusEffectInstance {
            effect_id: std::borrow::Cow::Borrowed(effect_id),
            amplifier: 0,
            duration,
            ambient: false,
            show_particles: true,
            show_icon: true,
        }],
        custom_name: None,
    });
    *arrow
        .item_stack
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = stack;
    arrow
}

pub mod bogged;
pub mod parched;
#[allow(clippy::module_inception)]
pub mod skeleton;
pub mod stray;
pub mod wither;

const SKELETON_FLEES: &[Flee] = &[Flee::new(
    3,
    TargetMatch::Type(&EntityType::WOLF),
    6.0,
    1.0,
    1.2,
)];

const SKELETON_HUNTS: &[Hunt] = &[
    Hunt::new(2, TargetMatch::Type(&EntityType::PLAYER), true),
    Hunt::new(3, TargetMatch::Type(&EntityType::IRON_GOLEM), true),
    hunting::baby_turtles(3, true),
];

pub struct SkeletonEntityBase {
    pub mob_entity: MobEntity,
    /// Vanilla `Skeleton.inPowderSnowTime`: ticks spent in powder snow counting
    /// towards the stray conversion trigger.
    pub in_powder_snow_time: AtomicI32,
    /// Vanilla `Skeleton.strayConversionTime`: ticks left of the shaking
    /// conversion, `-1` while not converting.
    pub stray_conversion_time: AtomicI32,
}

impl SkeletonEntityBase {
    /// A skeleton starts converting after 7 seconds in powder snow.
    pub const POWDER_SNOW_CONVERSION_TRIGGER_TICKS: i32 = 140;
    /// The shaking phase before the stray appears: 15 seconds.
    pub const STRAY_CONVERSION_TICKS: i32 = 300;

    pub fn new(entity: Entity) -> Arc<Self> {
        Self::with_hunts(entity, &[])
    }

    /// `extra` goes first, like vanilla subclasses adding targets before `super`.
    pub fn with_hunts(entity: Entity, extra: &[Hunt]) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let mob = Self {
            mob_entity,
            in_powder_snow_time: AtomicI32::new(0),
            stray_conversion_time: AtomicI32::new(-1),
        };
        let mob_arc = Arc::new(mob);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };
        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;
            let target_selector = &mob_arc.mob_entity.target_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(2, Box::new(RestrictSunGoal::new()));
            goal_selector.add_goal(3, Box::new(FleeSunGoal::new(1.0)));
            fleeing::apply(goal_selector, SKELETON_FLEES);
            // Vanilla `reassessWeaponGoal`: the bow or the melee goal at 4, by the held weapon.
            // Attack interval per type and difficulty (vanilla `getAttackInterval` and
            // `getHardAttackInterval`): skeletons 40 (20 on hard), bogged and parched 70 (50 on hard).
            let slow_shooter = mob_arc.mob_entity.living_entity.entity.entity_type
                == &EntityType::BOGGED
                || mob_arc.mob_entity.living_entity.entity.entity_type == &EntityType::PARCHED;
            let hard = mob_arc
                .mob_entity
                .living_entity
                .entity
                .world
                .load()
                .level_info
                .load()
                .difficulty
                == rocketmc_util::Difficulty::Hard;
            let attack_interval = match (slow_shooter, hard) {
                (false, false) => 40,
                (false, true) => 20,
                (true, false) => 70,
                (true, true) => 50,
            };
            goal_selector.add_goal(4, Box::new(BowAttackGoal::new(1.0, attack_interval, 15.0)));
            goal_selector.add_goal(
                4,
                Box::new(
                    MeleeAttackGoal::new(1.2, false)
                        .gated_by(|mob| !BowAttackGoal::is_holding_bow(mob)),
                ),
            );
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::water_avoiding(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(6, Box::new(RandomLookAroundGoal::default()));

            target_selector.add_goal(1, Box::new(RevengeGoal::new(true)));
            hunting::apply(target_selector, &mob_arc.mob_entity, extra);
            hunting::apply(target_selector, &mob_arc.mob_entity, SKELETON_HUNTS);
        };

        mob_arc
    }
}

pub fn wants_to_pick_up<M: Mob + ?Sized>(mob: &M, stack: &ItemStack) -> bool {
    !stack
        .item
        .has_tag(&rocketmc_data::tag::Item::MINECRAFT_SPEARS)
        && mob.can_hold_item(stack)
}

impl SkeletonEntityBase {
    /// Vanilla `Skeleton.tick`: a skeleton that can freeze and is kept in powder
    /// snow starts converting to a stray after 140 ticks, shakes for another
    /// 300 and then replaces itself with a stray.
    ///
    /// Only the regular skeleton converts: bogged and parched take freezing
    /// damage instead, strays and wither skeletons are immune.
    pub fn tick_stray_conversion(
        &self,
        mob: &dyn Mob,
        caller: &dyn EntityBase,
    ) -> Option<Arc<dyn EntityBase>> {
        let entity = &self.mob_entity.living_entity.entity;
        if !entity.is_alive() || self.mob_entity.is_no_ai() {
            return None;
        }

        if self.stray_conversion_time.load(Ordering::Relaxed) >= 0 {
            let remaining = self.stray_conversion_time.fetch_sub(1, Ordering::Relaxed);
            if remaining <= 0 {
                self.stray_conversion_time.store(-1, Ordering::Relaxed);
                entity.set_synced_data(
                    rocketmc_data::tracked_data::skeleton::DATA_STRAY_CONVERSION_ID,
                    false,
                );
                return self.finish_stray_conversion(mob);
            }
            return None;
        }

        if entity.is_in_powder_snow() && entity.can_freeze(caller) {
            let in_powder_snow_time = self.in_powder_snow_time.fetch_add(1, Ordering::Relaxed) + 1;
            if in_powder_snow_time >= Self::POWDER_SNOW_CONVERSION_TRIGGER_TICKS {
                self.in_powder_snow_time.store(0, Ordering::Relaxed);
                self.stray_conversion_time
                    .store(Self::STRAY_CONVERSION_TICKS, Ordering::Relaxed);
                // The tracked flag drives the client-side shaking animation.
                entity.set_synced_data(
                    rocketmc_data::tracked_data::skeleton::DATA_STRAY_CONVERSION_ID,
                    true,
                );
            }
        } else {
            self.in_powder_snow_time.store(0, Ordering::Relaxed);
        }
        None
    }

    /// Vanilla `Skeleton.convertToStray`: replace the skeleton with a stray at
    /// full health, keeping its equipment, and play the conversion sound.
    fn finish_stray_conversion(&self, mob: &dyn Mob) -> Option<Arc<dyn EntityBase>> {
        let entity = &self.mob_entity.living_entity.entity;
        let world = entity.world.load_full();
        let position = entity.pos.load();
        let is_silent = entity.is_silent();

        let converted = crate::entity::mob::conversion::convert_to(
            mob,
            &EntityType::STRAY,
            crate::entity::mob::conversion::ConversionParams::single(true, true),
            |to| {
                // The converted stray appears with full health, even when the
                // original skeleton did not.
                if let Some(living) = to.get_living_entity() {
                    living.set_health(living.get_max_health());
                }
            },
        );

        if converted.is_some() && !is_silent {
            world.play_sound_fine(
                rocketmc_data::sound::Sound::EntitySkeletonConvertedToStray,
                rocketmc_data::sound::SoundCategory::Hostile,
                &position,
                1.0,
                1.0,
            );
        }
        converted
    }
}

impl Mob for SkeletonEntityBase {
    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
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

        // AbstractSkeleton sets BOW on MAIN_HAND
        let living = &self.mob_entity.living_entity;
        let mut equipment = living
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        equipment.put(&EquipmentSlot::MAIN_HAND, ItemStack::new(1, &Item::BOW));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::ai::test_support::world;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn spawn_skeleton(world: &Arc<World>) -> Arc<super::skeleton::SkeletonEntity> {
        use rocketmc_util::math::vector3::Vector3;
        super::skeleton::SkeletonEntity::new(Entity::new(
            world.clone(),
            Vector3::new(0.0, 64.0, 0.0),
            &EntityType::SKELETON,
        ))
    }

    #[tokio::test]
    async fn skeleton_converts_to_stray_after_the_shaking_phase() -> TestResult {
        let folder = tempfile::tempdir()?;
        let world = world(&folder);
        let skeleton = spawn_skeleton(&world);
        skeleton.get_mob_entity().living_entity.set_health(20.0);

        // Jump straight into the shaking phase and run out the last tick.
        skeleton
            .base()
            .stray_conversion_time
            .store(1, Ordering::Relaxed);
        let _ = skeleton
            .base()
            .tick_stray_conversion(&*skeleton, &*skeleton);
        let converted = skeleton
            .base()
            .tick_stray_conversion(&*skeleton, &*skeleton);
        world.level.shutdown().await;

        assert!(skeleton.get_entity().is_removed());
        assert!(
            converted.is_some_and(|entity| entity.get_entity().entity_type == &EntityType::STRAY)
        );
        Ok(())
    }

    #[tokio::test]
    async fn noai_skeletons_do_not_convert() -> TestResult {
        let folder = tempfile::tempdir()?;
        let world = world(&folder);
        let skeleton = spawn_skeleton(&world);
        skeleton.get_mob_entity().living_entity.set_health(20.0);
        skeleton.get_mob_entity().set_no_ai(true);

        skeleton
            .base()
            .stray_conversion_time
            .store(1, Ordering::Relaxed);
        skeleton.mob_tick(&*skeleton);

        world.level.shutdown().await;
        assert!(!skeleton.get_entity().is_removed());
        Ok(())
    }
}
