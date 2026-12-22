use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering},
};

use rand::RngExt;
use rocketmc_data::damage::DamageType;
use rocketmc_data::effect::StatusEffect;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::potion::Effect;
use rocketmc_data::sound::Sound;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::codec::var_int::VarInt;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::{
    Entity, EntityBase,
    ageable::{AgeableData, AgeableMob},
    ai::{
        control::{
            smooth_swimming_look_control::SmoothSwimmingLookControl,
            smooth_swimming_move_control::SmoothSwimmingMoveControl,
        },
        goal::{
            Controls, Goal, active_target::ActiveTargetGoal, breed::BreedGoal,
            follow_parent::FollowParentGoal, look_around::RandomLookAroundGoal,
            look_at_entity::LookAtEntityGoal, melee_attack::MeleeAttackGoal, tempt::TemptGoal,
            try_find_water::TryFindWaterGoal, wander_around::WanderAroundGoal,
        },
        pathfinder::{Navigator, node::PathType},
        target_match::TargetMatch,
    },
    bucketable::{Bucketable, bucket_mob_pickup},
    mob::{Mob, MobEntity},
    passive::animal::Animal,
    player::Player,
    r#type::from_type,
};

/// Vanilla `Axolotl.TOTAL_PLAYDEAD_TIME`.
const TOTAL_PLAYDEAD_TIME: i32 = 200;
/// Vanilla `Axolotl.AXOLOTL_TOTAL_AIR_SUPPLY`.
const AXOLOTL_TOTAL_AIR_SUPPLY: i32 = 6000;
/// Vanilla `Axolotl.REHYDRATE_AIR_SUPPLY`: a splash water bottle restores
/// this much air.
const REHYDRATE_AIR_SUPPLY: i32 = 1800;
/// Vanilla `AxolotlAi` hunting cooldown after a fight ends.
const HUNTING_COOLDOWN_TICKS: i64 = 2400;
/// Vanilla `Axolotl.RARE_VARIANT_CHANCE`.
const RARE_VARIANT_CHANCE: i32 = 1200;
/// Vanilla `AxolotlAi.SPEED_MULTIPLIER_*`.
const SPEED_MULTIPLIER_WHEN_MAKING_LOVE: f64 = 0.2;
const SPEED_MULTIPLIER_WHEN_CHASING: f64 = 0.6;
const SPEED_MULTIPLIER_WHEN_FOLLOWING_ADULT: f64 = 0.6;
const SPEED_MULTIPLIER_WHEN_TEMPTED: f64 = 0.5;
const SPEED_MULTIPLIER_WHEN_IDLING: f64 = 0.5;

/// Vanilla `Axolotl.onStopAttacking` + `applySupportingEffects`: when one of
/// the axolotls' hunt targets dies to a player, every axolotl within 20
/// blocks of that player grants it Regeneration (and removes Mining Fatigue)
/// with itself as the effect source — the `minecraft:effects_changed` source
/// predicate behind `husbandry/kill_axolotl_target`.
pub fn apply_supporting_effects_to_killers(
    world: &crate::world::World,
    victim_id: i32,
    player: &Player,
) {
    let pos = player.position();
    // Vanilla: `body.getBoundingBox().inflate(20.0)` containing the player.
    let bounds = rocketmc_util::math::boundingbox::BoundingBox::new_array(
        [pos.x - 20.0, pos.y - 20.0, pos.z - 20.0],
        [pos.x + 20.0, pos.y + 20.0, pos.z + 20.0],
    );
    for entity in world.get_entities_at_box(&bounds) {
        if entity.get_entity().entity_type != &EntityType::AXOLOTL {
            continue;
        }
        let Some(mob) = entity.get_mob() else {
            continue;
        };
        // The axolotl must have been hunting the entity that died.
        if mob
            .get_mob_entity()
            .get_target()
            .map(|t| t.get_entity().entity_id)
            != Some(victim_id)
        {
            continue;
        }

        // Vanilla `applySupportingEffects`: Regeneration I for
        // `min(2400, 100 + previous duration)` when there is no active
        // Regeneration or it ends within 2399 ticks.
        let regen = player.living_entity.get_effect(&StatusEffect::REGENERATION);
        let ends_soon = regen.as_ref().is_some_and(|e| e.duration < 2400);
        if regen.is_none() || ends_soon {
            let previous = regen.as_ref().map_or(0, |e| e.duration);
            let duration = (100 + previous).min(2400);
            player.living_entity.add_effect_from(
                Effect {
                    effect_type: &StatusEffect::REGENERATION,
                    duration,
                    amplifier: 0,
                    ambient: false,
                    show_particles: true,
                    show_icon: true,
                    blend: false,
                },
                Some(&EntityType::AXOLOTL),
            );
        }
        player
            .living_entity
            .remove_effect(&StatusEffect::MINING_FATIGUE);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(i32)]
pub enum AxolotlVariant {
    #[default]
    Lucy = 0,
    Wild = 1,
    Gold = 2,
    Cyan = 3,
    Blue = 4,
}

impl AxolotlVariant {
    #[must_use]
    pub const fn from_id(id: i32) -> Self {
        match id {
            1 => Self::Wild,
            2 => Self::Gold,
            3 => Self::Cyan,
            4 => Self::Blue,
            _ => Self::Lucy,
        }
    }

    #[must_use]
    pub const fn id(self) -> i32 {
        self as i32
    }

    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim_start_matches("minecraft:") {
            "lucy" => Some(Self::Lucy),
            "wild" => Some(Self::Wild),
            "gold" => Some(Self::Gold),
            "cyan" => Some(Self::Cyan),
            "blue" => Some(Self::Blue),
            _ => None,
        }
    }

    #[must_use]
    pub const fn to_name(self) -> &'static str {
        match self {
            Self::Lucy => "lucy",
            Self::Wild => "wild",
            Self::Gold => "gold",
            Self::Cyan => "cyan",
            Self::Blue => "blue",
        }
    }

    /// Vanilla `Axolotl.Variant.getCommonSpawnVariant`: natural spawns only
    /// roll the four common variants, never blue.
    #[must_use]
    pub fn common_spawn_variant() -> Self {
        let mut rng = rand::rng();
        match rng.random_range(0..4) {
            1 => Self::Wild,
            2 => Self::Gold,
            3 => Self::Cyan,
            _ => Self::Lucy,
        }
    }

    /// Vanilla `useRareVariant` + `getRareSpawnVariant`: one in 1200 breeding
    /// rolls produces a blue baby.
    #[must_use]
    pub fn breed_variant_or_rare(parent_a: Self, parent_b: Self) -> Self {
        let mut rng = rand::rng();
        if rng.random_range(0..RARE_VARIANT_CHANCE) == 0 {
            Self::Blue
        } else {
            // Vanilla `random.nextBoolean()` picks either parent's variant.
            if rng.random::<bool>() {
                parent_a
            } else {
                parent_b
            }
        }
    }
}

pub struct AxolotlEntity {
    pub mob_entity: MobEntity,
    pub ageable_data: AgeableData,
    pub variant: AtomicI32,
    pub playing_dead: AtomicBool,
    pub from_bucket: AtomicBool,
    pub play_dead_ticks: AtomicI32,
    /// Vanilla `HAS_HUNTING_COOLDOWN` memory: hunts are paused for this many
    /// ticks after a fight ends.
    hunting_cooldown: AtomicI64,
    /// Whether the axolotl currently has an attack target; the moment it
    /// loses one the hunting cooldown starts (vanilla leaves the FIGHT
    /// activity).
    was_hunting: AtomicBool,
}

/// Vanilla `AxolotlAi.PlayDead`: while the play-dead ticks count down, the
/// axolotl stops moving and looking around, and regenerates.
struct PlayDeadGoal {
    axolotl: Weak<AxolotlEntity>,
    goal_control: Controls,
}

impl PlayDeadGoal {
    const fn new(axolotl: Weak<AxolotlEntity>) -> Self {
        Self {
            axolotl,
            goal_control: Controls::MOVE.union(Controls::LOOK).union(Controls::JUMP),
        }
    }
}

impl Goal for PlayDeadGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(axolotl) = self.axolotl.upgrade() else {
            return false;
        };
        axolotl.play_dead_ticks.load(Ordering::Relaxed) > 0 && mob.get_entity().is_in_water()
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        let Some(axolotl) = self.axolotl.upgrade() else {
            return false;
        };
        axolotl.play_dead_ticks.load(Ordering::Relaxed) > 0 && mob.get_entity().is_in_water()
    }

    fn start(&mut self, mob: &dyn Mob) {
        // Vanilla `PlayDead.start`: clear walk and look targets, then
        // Regeneration I for the full play-dead duration.
        mob.get_mob_entity().steered().navigator().stop();
        if let Some(axolotl) = self.axolotl.upgrade() {
            axolotl.mob_entity.living_entity.add_effect(Effect {
                effect_type: &StatusEffect::REGENERATION,
                duration: TOTAL_PLAYDEAD_TIME,
                amplifier: 0,
                ambient: false,
                show_particles: true,
                show_icon: true,
                blend: false,
            });
        }
    }

    fn controls(&self) -> Controls {
        self.goal_control
    }
}

/// Vanilla `AxolotlAttackablesSensor.isMatchingEntity`: targets must be in
/// the water (the 8-block detection distance is the halved follow range on
/// the goal itself).
fn target_in_detection_range(
    _hunter: &dyn Mob,
    target: &crate::entity::living::LivingEntity,
    _world: &crate::world::World,
) -> bool {
    target.entity.is_in_water()
}

/// Gate for the hunt-target search: paused while the hunting cooldown runs
/// (vanilla `isHuntTarget` checks `HAS_HUNTING_COOLDOWN`).
fn hunting_cooldown_over(mob: &dyn Mob) -> bool {
    mob.cast_any()
        .downcast_ref::<AxolotlEntity>()
        .is_some_and(|axolotl| axolotl.hunting_cooldown.load(Ordering::Relaxed) <= 0)
}

impl AxolotlEntity {
    /// Clears the attack target and stops pathing, like the wolf's
    /// `stop_and_forget_target` (vanilla `Brain.eraseMemory(ATTACK_TARGET)`).
    fn stop_and_forget_target(&self) {
        self.mob_entity.steered().navigator().stop();
        self.set_mob_target(
            None,
            crate::plugin::api::events::entity::entity_target::TargetReason::ForgotTarget,
        );
    }

    pub fn new(entity: Entity) -> Arc<Self> {
        let mut mob_entity = MobEntity::new(entity);
        // Vanilla `Axolotl` constructor: amphibious navigation that can path
        // through water, and smooth-swimming controls that freeze while
        // playing dead (the goal selector holds the movement).
        *mob_entity
            .move_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Box::new(SmoothSwimmingMoveControl::new(85, 10, 0.1, 0.5, false));
        *mob_entity
            .look_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Box::new(SmoothSwimmingLookControl::new(20));
        {
            let navigator = mob_entity
                .navigator
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *navigator = Navigator::amphibious(false);
            navigator.set_pathfinding_malus(PathType::Water, 0.0)
        };

        let variant = AxolotlVariant::common_spawn_variant();
        let axolotl = Self {
            mob_entity,
            ageable_data: AgeableData::default(),
            variant: AtomicI32::new(variant.id()),
            playing_dead: AtomicBool::new(false),
            from_bucket: AtomicBool::new(false),
            play_dead_ticks: AtomicI32::new(0),
            hunting_cooldown: AtomicI64::new(0),
            was_hunting: AtomicBool::new(false),
        };
        let mob_arc = Arc::new(axolotl);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            // Vanilla `AxolotlAi` activities as goals: play dead above
            // everything (it replaces every non-core behavior in the brain),
            // then find water, breed, tempt, follow adults, hunt and idle.
            goal_selector.add_goal(0, Box::new(PlayDeadGoal::new(Arc::downgrade(&mob_arc))));
            goal_selector.add_goal(1, Box::new(TryFindWaterGoal::new()));
            goal_selector.add_goal(2, BreedGoal::new(SPEED_MULTIPLIER_WHEN_MAKING_LOVE));
            goal_selector.add_goal(
                3,
                Box::new(TemptGoal::with_tag(
                    SPEED_MULTIPLIER_WHEN_TEMPTED,
                    &tag::Item::MINECRAFT_AXOLOTL_FOOD,
                    false,
                )),
            );
            goal_selector.add_goal(
                4,
                Box::new(FollowParentGoal::new(SPEED_MULTIPLIER_WHEN_FOLLOWING_ADULT)),
            );
            goal_selector.add_goal(
                5,
                Box::new(MeleeAttackGoal::new(SPEED_MULTIPLIER_WHEN_CHASING, false)),
            );
            goal_selector.add_goal(
                6,
                Box::new(WanderAroundGoal::new(SPEED_MULTIPLIER_WHEN_IDLING)),
            );
            goal_selector.add_goal(
                7,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 6.0),
            );
            goal_selector.add_goal(8, Box::new(RandomLookAroundGoal::default()));
        };

        {
            let target_selector = &mob_arc.mob_entity.target_selector;

            // Vanilla `AxolotlAttackablesSensor`: `#axolotl_always_hostiles`
            // (drowned, guardians) are always attacked, `#axolotl_hunt_targets`
            // only outside the hunting cooldown; targets must be in water and
            // within the 8-block detection distance (follow range 16 halved).
            target_selector.add_goal(
                1,
                ActiveTargetGoal::with_default(
                    &mob_arc.mob_entity,
                    TargetMatch::Tag(&tag::EntityType::MINECRAFT_AXOLOTL_ALWAYS_HOSTILES),
                    false,
                )
                .selecting(target_in_detection_range)
                .scale_range(0.5),
            );
            target_selector.add_goal(
                2,
                ActiveTargetGoal::with_default(
                    &mob_arc.mob_entity,
                    TargetMatch::Tag(&tag::EntityType::MINECRAFT_AXOLOTL_HUNT_TARGETS),
                    false,
                )
                .selecting(target_in_detection_range)
                .gated_by(hunting_cooldown_over)
                .scale_range(0.5),
            );
        };

        mob_arc
    }

    #[must_use]
    pub fn get_variant(&self) -> AxolotlVariant {
        AxolotlVariant::from_id(self.variant.load(Ordering::Relaxed))
    }

    pub fn set_variant(&self, variant: AxolotlVariant) {
        self.variant.store(variant.id(), Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::axolotl::DATA_VARIANT,
            VarInt(variant.id()),
        );
    }

    #[must_use]
    pub fn is_playing_dead(&self) -> bool {
        self.playing_dead.load(Ordering::Relaxed)
    }

    pub fn set_playing_dead(&self, playing_dead: bool) {
        self.playing_dead.store(playing_dead, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::axolotl::DATA_PLAYING_DEAD,
            playing_dead,
        );
    }

    #[must_use]
    pub fn is_from_bucket(&self) -> bool {
        self.from_bucket.load(Ordering::Relaxed)
    }

    pub fn set_from_bucket(&self, from_bucket: bool) {
        self.from_bucket.store(from_bucket, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::axolotl::FROM_BUCKET,
            from_bucket,
        );
    }

    /// Vanilla `Axolotl.rehydrate`: a splash water bottle restores 1800 air.
    pub fn rehydrate(&self) {
        let entity = self.get_entity();
        let new_air = (entity.air_supply.load(Ordering::Relaxed) + REHYDRATE_AIR_SUPPLY)
            .min(AXOLOTL_TOTAL_AIR_SUPPLY);
        entity.set_air_supply(new_air);
    }

    /// Vanilla `Axolotl.handleAirSupply`: out of water or rain the air supply
    /// ticks down; at -20 the axolotl takes dry-out damage and the supply
    /// resets. In water or rain it refills completely.
    fn handle_air_supply(&self, pre_tick_air_supply: i32) {
        let entity = self.get_entity();
        if self.mob_entity.living_entity.is_alive() && !entity.is_in_water_or_rain() {
            entity.set_air_supply(pre_tick_air_supply - 1);
            if entity.air_supply.load(Ordering::Relaxed) < -crate::entity::breath::DROWNING_INTERVAL
            {
                entity.set_air_supply(0);
                self.damage(
                    self,
                    crate::entity::breath::DROWNING_DAMAGE,
                    DamageType::DRY_OUT,
                );
            }
        } else {
            entity.set_air_supply(AXOLOTL_TOTAL_AIR_SUPPLY);
        }
    }
}

impl AgeableMob for AxolotlEntity {
    fn get_ageable_data(&self) -> &AgeableData {
        &self.ageable_data
    }
}

impl Animal for AxolotlEntity {
    fn is_food(&self, item_stack: &ItemStack) -> bool {
        // Vanilla `Axolotl.isFood`: only `#minecraft:axolotl_food`
        // (the bucket of tropical fish).
        item_stack.item.has_tag(&tag::Item::MINECRAFT_AXOLOTL_FOOD)
    }

    /// Vanilla `Axolotl.getBreedOffspring`: the baby's variant is blue on a
    /// 1/1200 roll, otherwise either parent's variant.
    fn get_breed_offspring(&self, partner: &dyn EntityBase) -> Arc<dyn EntityBase> {
        let entity = self.get_entity();
        let baby = from_type(
            entity.entity_type,
            entity.pos.load(),
            &entity.world.load(),
            uuid::Uuid::new_v4(),
        );
        if let Some(axolotl) = baby.cast_any().downcast_ref::<Self>() {
            let partner_variant = partner
                .cast_any()
                .downcast_ref::<Self>()
                .map_or(AxolotlVariant::default(), Self::get_variant);
            axolotl.set_variant(AxolotlVariant::breed_variant_or_rare(
                self.get_variant(),
                partner_variant,
            ));
            axolotl
                .get_mob_entity()
                .persistence_required
                .store(true, Ordering::Relaxed);
        }
        baby
    }

    /// Vanilla `Axolotl.usePlayerItem`: feeding a tropical fish bucket
    /// hands a water bucket back.
    fn use_player_item(&self, player: &Arc<Player>, item_stack: &mut ItemStack) {
        if item_stack.item == &Item::TROPICAL_FISH_BUCKET {
            crate::item::items::bucket::create_filled_result(
                item_stack,
                player,
                ItemStack::new(1, &Item::WATER_BUCKET),
                false,
            );
        } else {
            item_stack.decrement_unless_creative(player.gamemode.load(), 1);
        }
    }
}

impl Bucketable for AxolotlEntity {
    fn is_from_bucket(&self) -> bool {
        Self::is_from_bucket(self)
    }

    fn set_from_bucket(&self, from_bucket: bool) {
        Self::set_from_bucket(self, from_bucket)
    }

    fn bucket_item(&self) -> &'static Item {
        &Item::AXOLOTL_BUCKET
    }

    fn pickup_sound(&self) -> Sound {
        Sound::ItemBucketFillAxolotl
    }

    /// Vanilla `Axolotl.saveToBucketTag`: the default data plus the variant,
    /// age and age lock.
    fn save_to_bucket_tag(&self, bucket: &mut ItemStack) {
        self.save_default_data_to_bucket_tag(bucket);
        bucket.set_data_component(rocketmc_data::data_component_impl::AxolotlVariantImpl {
            value: self.get_variant().to_name().into(),
        });
        if let Some(data) = bucket
            .get_data_component_mut::<rocketmc_data::data_component_impl::BucketEntityDataImpl>()
        {
            let nbt = data.nbt.get_or_insert_with(NbtCompound::new);
            nbt.put_int("Age", self.get_age());
            nbt.put_bool("AgeLocked", self.is_age_locked());
        }
    }

    /// Vanilla `Axolotl.loadFromBucketTag`.
    fn load_from_bucket_tag(&self, nbt: &NbtCompound) {
        self.load_default_data_from_bucket_tag(nbt);
        self.set_age(nbt.get_int("Age").unwrap_or(0));
        self.set_age_locked(nbt.get_bool("AgeLocked").unwrap_or(false));
    }
}

impl Mob for AxolotlEntity {
    /// Vanilla `Axolotl.getAmbientSound`: different idle sounds in and out of
    /// water, and none while playing dead.
    fn get_ambient_sound(&self) -> Option<Sound> {
        if self.is_playing_dead() {
            return None;
        }
        Some(if self.get_entity().is_in_water() {
            Sound::EntityAxolotlIdleWater
        } else {
            Sound::EntityAxolotlIdleAir
        })
    }

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn as_bucketable(&self) -> Option<&dyn Bucketable> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_int("Variant", self.get_variant().id());
        nbt.put_bool("FromBucket", self.is_from_bucket());
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(variant) = nbt.get_int("Variant") {
            self.set_variant(AxolotlVariant::from_id(variant));
        }
        if let Some(from_bucket) = nbt.get_bool("FromBucket") {
            self.set_from_bucket(from_bucket);
        }
    }

    fn mob_set_variant_name(&self, name: &str) {
        if let Some(variant) = AxolotlVariant::from_name(name) {
            self.set_variant(variant);
        }
    }

    fn mob_max_air_supply(&self) -> i32 {
        AXOLOTL_TOTAL_AIR_SUPPLY
    }

    /// Vanilla `Axolotl.isPushedByFluid`.
    fn mob_is_pushed_by_fluids(&self) -> bool {
        false
    }

    /// Vanilla `Axolotl.removeWhenFarAway`: bucket or named axolotls stay.
    fn remove_when_far_away(&self, _distance_sq: f64) -> bool {
        !self.is_from_bucket() && self.get_entity().custom_name.load().is_none()
    }

    /// Vanilla `Axolotl.requiresCustomPersistence`.
    fn requires_custom_persistence(&self) -> bool {
        self.is_from_bucket()
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    /// Vanilla `Axolotl.baseTick`: the air supply uses the inverted
    /// (dry-out) semantics, not the drowning default.
    fn base_tick(&self) {
        let air_supply = self.get_entity().air_supply.load(Ordering::Relaxed);
        if !self.mob_entity.is_no_ai() {
            self.handle_air_supply(air_supply);
        }
    }

    /// Vanilla `Axolotl.customServerAiStep`: count down the play-dead ticks
    /// and the hunting cooldown, and sync the playing-dead flag.
    fn custom_server_ai_step(&self, _caller: &dyn EntityBase) {
        let play_dead_ticks = self.play_dead_ticks.load(Ordering::Relaxed);
        let playing_dead = if play_dead_ticks > 0 {
            self.play_dead_ticks
                .store(play_dead_ticks - 1, Ordering::Relaxed);
            true
        } else {
            false
        };
        if self.is_playing_dead() != playing_dead {
            self.set_playing_dead(playing_dead);
            // Vanilla's PLAY_DEAD activity replaces FIGHT: the attack target
            // is forgotten when playing dead starts.
            if playing_dead {
                self.stop_and_forget_target();
            }
        }

        // Vanilla `AxolotlAi.updateActivity`: leaving the fight starts the
        // 2400-tick hunting cooldown.
        let has_target = self.mob_entity.get_target().is_some();
        let was_hunting = self.was_hunting.swap(has_target, Ordering::Relaxed);
        if was_hunting && !has_target {
            self.hunting_cooldown
                .store(HUNTING_COOLDOWN_TICKS, Ordering::Relaxed);
        }

        let cooldown = self.hunting_cooldown.load(Ordering::Relaxed);
        if cooldown > 0 {
            self.hunting_cooldown.store(cooldown - 1, Ordering::Relaxed);
        }
    }

    /// Vanilla `Axolotl.hurtServer`: a damaging hit in water from a living
    /// attacker can start playing dead — a 1/3 chance, doubled up when the
    /// hit is heavy or the axolotl is below half health, never when the hit
    /// would kill it or it is already playing dead.
    fn mob_hurt_server(
        &self,
        amount: f32,
        _damage_type: DamageType,
        _position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        cause: Option<&dyn EntityBase>,
    ) -> Option<bool> {
        let living = &self.mob_entity.living_entity;
        let current_health = living.health.load();
        if !self.mob_entity.is_no_ai() {
            let mut rng = self.get_random();
            if rng.random_range(0..3) == 0
                && (f32::from(rng.random_range(0..3u8)) < amount
                    || current_health / living.get_max_health() < 0.5)
                && amount < current_health
                && self.get_entity().is_in_water()
                && (source.is_some() || cause.is_some())
                && !self.is_playing_dead()
            {
                self.play_dead_ticks
                    .store(TOTAL_PLAYDEAD_TIME, Ordering::Relaxed);
            }
        }
        None
    }

    /// Vanilla `Axolotl.travelInWater`.
    fn travel_in_water(&self, caller: &dyn EntityBase, _gravity: f64, _falling: bool) {
        let living = &self.mob_entity.living_entity;
        let entity = &living.entity;
        entity.update_velocity_from_input(
            living.movement_input.load(),
            f64::from(living.get_speed()),
        );
        living.make_move(caller);
        entity.velocity.store(entity.velocity.load() * 0.9);
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if is_baby {
            entity.set_synced_data(rocketmc_data::tracked_data::axolotl::DATA_BABY_ID, true);
        }
        entity.set_synced_data(
            rocketmc_data::tracked_data::axolotl::DATA_VARIANT,
            VarInt(self.get_variant().id()),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::axolotl::DATA_PLAYING_DEAD,
            self.is_playing_dead(),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::axolotl::FROM_BUCKET,
            self.is_from_bucket(),
        );
    }

    /// Vanilla `Axolotl.mobInteract`: a water bucket picks the axolotl up
    /// into an axolotl bucket (keeping variant, age and name); everything
    /// else falls through to the animal food handling.
    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        if let Some(picked_up) = bucket_mob_pickup(player, item_stack, self) {
            return picked_up;
        }

        self.animal_interact(player, item_stack)
    }

    /// Vanilla `Axolotl.canBeSeenAsEnemy`: hostiles cannot target an
    /// axolotl that is playing dead.
    fn mob_can_be_seen_as_enemy(&self) -> bool {
        !self.is_playing_dead() && Mob::default_can_be_seen_as_enemy(self)
    }
}
