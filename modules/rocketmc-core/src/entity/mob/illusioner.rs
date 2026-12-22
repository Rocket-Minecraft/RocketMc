use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex, Weak};

use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::effect::StatusEffect;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::potion::Effect;
use rocketmc_data::sound::Sound;
use rocketmc_data::sound::SoundCategory;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::ai::goal::{Controls, Goal};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::mob::equipment::RegionalDifficulty;
use crate::entity::mob::evoker::{IllagerSpell, spell_cast_allowed};
use crate::plugin::api::events::entity::entity_target::TargetReason;
use crate::world::World;

use crate::entity::ai::behavior::fleeing::{self, Flee};
use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        bow_attack::BowAttackGoal, look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal, swim::SwimGoal, wander_around::WanderAroundGoal,
    },
    mob::{
        Mob, MobEntity,
        patrol::{LongDistancePatrolGoal, PatrolData, PatrollingMonster},
        raider::{
            self, HoldGroundAttackGoal, ObtainRaidLeaderBannerGoal, PathfindToRaidGoal, Raider,
            RaiderCelebrationGoal, RaiderData, RaiderMoveThroughVillageGoal,
        },
    },
};

const ILLUSIONER_FLEES: &[Flee] = &[raider::flee_creaking(3, 1.0, 1.2)];

const ILLUSIONER_HUNTS: &[Hunt] = &[
    Hunt::new(2, TargetMatch::Type(&EntityType::PLAYER), true).forget_unseen_after(300),
    Hunt::new(3, TargetMatch::VILLAGER_LIKE, false).forget_unseen_after(300),
    Hunt::new(3, TargetMatch::Type(&EntityType::IRON_GOLEM), false).forget_unseen_after(300),
];

/// Vanilla `IllusionerBlindnessSpellGoal`: every 15 s of cooldown, the
/// illusioner blinds its current target for 20 s (if the target is not
/// already blind) and plays the prepare-blindness sound.
///
/// Mirror images use four temporary Illusioner entities synchronized to the
/// source Illusioner's transform; clones cannot recursively cast spells.
#[derive(Default)]
struct BlindnessSpellGoal {
    spell_cooldown: AtomicI32,
    casting: Mutex<i32>,
}

/// Vanilla spell cooldown for the blindness spell.
const BLINDNESS_COOLDOWN_TICKS: i32 = 340;
/// Vanilla blindness duration applied to the target.
const BLINDNESS_DURATION: i32 = 400;
/// Ticks the casting animation plays before the effect lands.
const CASTING_TICKS: i32 = 20;
/// Vanilla mirror-spell cooldown (same spell interval as blindness).
const MIRROR_COOLDOWN_TICKS: i32 = 340;
/// How long each mirror image lives (vanilla: the client illusion runs 60
/// ticks, and the images shoot 3 arrows in that window).
const MIRROR_CLONE_LIFETIME_TICKS: i32 = 60;
/// Vanilla mirror image count.
const MIRROR_CLONE_COUNT: usize = 4;
/// The real illusioner stays invisible for a moment longer than the clones.
const MIRROR_INVISIBILITY_TICKS: i32 = MIRROR_CLONE_LIFETIME_TICKS + 40;

/// Vanilla `IllusionerMirrorSpellGoal`: on cast, the real illusioner turns
/// invisible and four mirror images spawn around it; each image shoots at
/// the target with its bow and vanishes in a poof of particles.
#[derive(Default)]
struct MirrorSpellGoal {
    spell_cooldown: AtomicI32,
    casting: Mutex<i32>,
}

impl Goal for MirrorSpellGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if self.spell_cooldown.load(Ordering::Relaxed) > 0
            || mob
                .get_entity()
                .cast_any()
                .downcast_ref::<IllusionerEntity>()
                .is_some_and(|illusioner| illusioner.mirror_clone_ticks.load(Ordering::Relaxed) > 0)
        {
            return false;
        }
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        let Some(living) = target.get_living_entity() else {
            return false;
        };
        !living.dead.load(Ordering::Relaxed)
            && mob.has_line_of_sight(target.get_entity())
            && mob
                .get_mob_entity()
                .living_entity
                .get_effect(&StatusEffect::INVISIBILITY)
                .is_none()
    }

    fn start(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        let world = entity.world.load();
        *self
            .casting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = CASTING_TICKS;
        self.spell_cooldown
            .store(MIRROR_COOLDOWN_TICKS, Ordering::Relaxed);
        world.play_sound_fine(
            Sound::EntityIllusionerPrepareMirror,
            SoundCategory::Hostile,
            &entity.pos.load(),
            1.0,
            1.0,
        );
    }

    fn tick(&mut self, mob: &dyn Mob) {
        if self.spell_cooldown.load(Ordering::Relaxed) > 0 {
            self.spell_cooldown.fetch_sub(1, Ordering::Relaxed);
        }
        let mut casting = self
            .casting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *casting > 0 {
            *casting -= 1;
            if *casting == 0 {
                drop(casting);
                Self::cast(mob);
            }
        }
    }

    fn stop(&mut self, _mob: &dyn Mob) {
        *self
            .casting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = 0;
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::empty()
    }
}

impl MirrorSpellGoal {
    /// Vanilla `IllusionerMirrorSpellGoal#performSpellCasting` + the clone
    /// lifetime handled in `custom_server_ai_step`.
    fn cast(mob: &dyn Mob) {
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        let world = entity.world.load();
        let Some(target) = mob_entity.get_target() else {
            return;
        };
        if !spell_cast_allowed(entity, IllagerSpell::Disappear) {
            return;
        }

        // The real illusioner hides while the images do the shooting.
        let invisibility = Effect {
            effect_type: &StatusEffect::INVISIBILITY,
            duration: MIRROR_INVISIBILITY_TICKS,
            amplifier: 0,
            ambient: true,
            show_particles: false,
            show_icon: false,
            blend: true,
        };
        mob_entity.living_entity.add_effect(invisibility);

        let pos = entity.pos.load();
        for i in 0..MIRROR_CLONE_COUNT {
            let angle = std::f64::consts::FRAC_PI_4 + i as f64 * std::f64::consts::FRAC_PI_2;
            let spawn_pos =
                Vector3::new(pos.x + angle.sin() * 1.5, pos.y, pos.z + angle.cos() * 1.5);
            let clone = crate::entity::r#type::from_type(
                &EntityType::ILLUSIONER,
                spawn_pos,
                &world,
                uuid::Uuid::new_v4(),
            );
            if let Some(clone) = clone.cast_any().downcast_ref::<IllusionerEntity>() {
                clone
                    .mirror_clone_ticks
                    .store(MIRROR_CLONE_LIFETIME_TICKS, Ordering::Relaxed);
                clone
                    .mirror_source_id
                    .store(entity.entity_id, Ordering::Relaxed);
                clone.mirror_image_index.store(i as i32, Ordering::Relaxed);
                clone.set_mob_target(Some(target.clone()), TargetReason::IllusionerCastSpell);
            }
            world.spawn_entity_non_save(clone);
        }

        world.play_sound_fine(
            Sound::EntityIllusionerCastSpell,
            SoundCategory::Hostile,
            &pos,
            1.0,
            1.0,
        );
        world.spawn_particle(
            pos.add(&Vector3::new(0.0, 2.0, 0.0)),
            Vector3::new(0.3, 0.3, 0.3),
            0.02,
            12,
            rocketmc_data::particle::Particle::Witch,
        );
    }
}

impl Goal for BlindnessSpellGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if self.spell_cooldown.load(Ordering::Relaxed) > 0
            || mob
                .get_entity()
                .cast_any()
                .downcast_ref::<IllusionerEntity>()
                .is_some_and(|illusioner| illusioner.mirror_clone_ticks.load(Ordering::Relaxed) > 0)
        {
            return false;
        }
        let Some(target) = mob.get_mob_entity().get_target() else {
            return false;
        };
        let Some(living) = target.get_living_entity() else {
            return false;
        };
        !living.dead.load(Ordering::Relaxed)
            && living.get_effect(&StatusEffect::BLINDNESS).is_none()
            && mob.has_line_of_sight(target.get_entity())
    }

    fn start(&mut self, mob: &dyn Mob) {
        let entity = &mob.get_mob_entity().living_entity.entity;
        let world = entity.world.load();
        *self
            .casting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = CASTING_TICKS;
        self.spell_cooldown
            .store(BLINDNESS_COOLDOWN_TICKS, Ordering::Relaxed);
        world.play_sound_fine(
            Sound::EntityIllusionerPrepareBlindness,
            SoundCategory::Hostile,
            &entity.pos.load(),
            1.0,
            1.0,
        );
    }

    fn tick(&mut self, mob: &dyn Mob) {
        if self.spell_cooldown.load(Ordering::Relaxed) > 0 {
            self.spell_cooldown.fetch_sub(1, Ordering::Relaxed);
        }
        let mut casting = self
            .casting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *casting > 0 {
            *casting -= 1;
            if *casting == 0 {
                drop(casting);
                let mob_entity = mob.get_mob_entity();
                let Some(target) = mob_entity.get_target() else {
                    return;
                };
                let Some(living) = target.get_living_entity() else {
                    return;
                };
                if !spell_cast_allowed(&mob_entity.living_entity.entity, IllagerSpell::Blindness) {
                    return;
                }
                let world = mob_entity.living_entity.entity.world.load();
                let blindness = Effect {
                    effect_type: &StatusEffect::BLINDNESS,
                    duration: BLINDNESS_DURATION,
                    amplifier: 0,
                    ambient: false,
                    show_particles: true,
                    show_icon: true,
                    blend: true,
                };
                if let Some(player) = target.get_player() {
                    player.send_effect(&blindness);
                    player.living_entity.add_effect(blindness);
                } else {
                    living.add_effect(blindness);
                }
                let pos = mob_entity.living_entity.entity.pos.load();
                world.play_sound_fine(
                    Sound::EntityIllusionerCastSpell,
                    SoundCategory::Hostile,
                    &pos,
                    1.0,
                    1.0,
                );
                world.spawn_particle(
                    pos.add(&Vector3::new(0.0, 2.0, 0.0)),
                    Vector3::new(0.3, 0.3, 0.3),
                    0.02,
                    12,
                    rocketmc_data::particle::Particle::Witch,
                );
            }
        }
    }

    fn stop(&mut self, _mob: &dyn Mob) {
        *self
            .casting
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = 0;
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::empty()
    }
}

pub struct IllusionerEntity {
    pub mob_entity: MobEntity,
    pub raider_data: RaiderData,
    /// Ticks left before this illusioner (a mirror image) poofs out.
    pub mirror_clone_ticks: AtomicI32,
    /// Server entity id of the real Illusioner which created this image.
    pub mirror_source_id: AtomicI32,
    /// Stable image slot used to keep the four images in mirrored positions.
    pub mirror_image_index: AtomicI32,
}

impl IllusionerEntity {
    #[must_use]
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let illusioner = Self {
            mob_entity,
            raider_data: RaiderData::default(),
            mirror_clone_ticks: AtomicI32::new(0),
            mirror_source_id: AtomicI32::new(0),
            mirror_image_index: AtomicI32::new(-1),
        };
        let mob_arc = Arc::new(illusioner);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(1, Box::new(ObtainRaidLeaderBannerGoal));
            goal_selector.add_goal(2, Box::new(HoldGroundAttackGoal::new(10.0)));
            // Vanilla `Illusioner`: ranged bow attack (40-tick interval,
            // 12-block range).
            goal_selector.add_goal(4, Box::new(BowAttackGoal::new(1.0, 40, 12.0)));
            goal_selector.add_goal(2, Box::new(BlindnessSpellGoal::default()));
            goal_selector.add_goal(2, Box::new(MirrorSpellGoal::default()));
            fleeing::apply(goal_selector, ILLUSIONER_FLEES);
            goal_selector.add_goal(4, Box::new(LongDistancePatrolGoal::new(0.7, 0.595)));
            goal_selector.add_goal(4, Box::new(RaiderMoveThroughVillageGoal::new(1.05)));
            goal_selector.add_goal(4, Box::new(PathfindToRaidGoal::default()));
            goal_selector.add_goal(5, Box::new(RaiderCelebrationGoal));
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(1, raider::revenge_goal());
            hunting::apply(target_selector, &mob_arc.mob_entity, ILLUSIONER_HUNTS);
        };

        mob_arc
    }
}

impl Mob for IllusionerEntity {
    fn populate_default_equipment_slots(
        &self,
        _world: &Arc<World>,
        _difficulty: &RegionalDifficulty,
    ) {
        // Vanilla `Illusioner`: spawns holding a bow.
        let living = &self.mob_entity.living_entity;
        let mut equipment = living
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        equipment.put(&EquipmentSlot::MAIN_HAND, ItemStack::new(1, &Item::BOW));
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn custom_server_ai_step(&self, _caller: &dyn EntityBase) {
        // Mirror images are positional projections of their source Illusioner,
        // not autonomous mobs. Keep their transform synchronized every tick.
        let ticks = self.mirror_clone_ticks.load(Ordering::Relaxed);
        if ticks > 0 {
            let entity = &self.mob_entity.living_entity.entity;
            let world = entity.world.load();
            let source_id = self.mirror_source_id.load(Ordering::Relaxed);
            let Some(source) = world.get_entity_by_id(source_id) else {
                entity.remove();
                return;
            };
            let source_entity = source.get_entity();
            let source_pos = source_entity.pos.load();
            let image_index = self.mirror_image_index.load(Ordering::Relaxed).max(0) as f64;
            let angle = std::f64::consts::FRAC_PI_4 + image_index * std::f64::consts::FRAC_PI_2;
            let local_x = angle.sin() * 1.5;
            let local_z = angle.cos() * 1.5;
            let yaw = f64::from(source_entity.yaw.load()).to_radians();
            let offset_x = local_x * yaw.cos() - local_z * yaw.sin();
            let offset_z = local_x * yaw.sin() + local_z * yaw.cos();
            entity.set_pos(source_pos.add(&Vector3::new(offset_x, 0.0, offset_z)));
            entity.set_rotation(source_entity.yaw.load(), source_entity.pitch.load());
            entity.set_velocity(Vector3::new(0.0, 0.0, 0.0));

            let remaining = self.mirror_clone_ticks.fetch_sub(1, Ordering::Relaxed);
            if remaining == 1 {
                let pos = entity.pos.load();
                world.spawn_particle(
                    pos.add(&Vector3::new(0.0, 1.0, 0.0)),
                    Vector3::new(0.2, 0.2, 0.2),
                    0.02,
                    8,
                    rocketmc_data::particle::Particle::Poof,
                );
                entity.remove();
            }
        }
    }

    fn as_patrolling_monster(&self) -> Option<&dyn PatrollingMonster> {
        Some(self)
    }

    fn as_raider(&self) -> Option<&dyn Raider> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        self.write_raider_nbt(nbt);
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.read_raider_nbt(nbt);
    }
}

impl PatrollingMonster for IllusionerEntity {
    fn get_patrol_data(&self) -> &PatrolData {
        &self.raider_data.patrol_data
    }
}

impl Raider for IllusionerEntity {
    fn get_raider_data(&self) -> &RaiderData {
        &self.raider_data
    }

    fn get_celebrate_sound(&self) -> Sound {
        Sound::EntityEvokerCelebrate
    }
}
