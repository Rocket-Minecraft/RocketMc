use std::sync::{
    Arc, Weak,
    atomic::{AtomicU8, Ordering},
};

use rand::RngExt;
use rocketmc_data::BlockState;
use rocketmc_data::damage::DamageType;
use rocketmc_data::data_component_impl::{EquipmentSlot, EquippableImpl, IDSet, RepairableImpl};
use rocketmc_data::entity::{EntityStatus, EntityType};
use rocketmc_data::game_event::GameEvent;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::{self, Taggable};
use rocketmc_data::wolf_sound_variant::WolfSoundVariant;
use rocketmc_data::wolf_variant::WolfVariant;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::bedrock::server::ActorEventID;
use rocketmc_protocol::codec::item_stack_seralizer::ItemStackSerializer;
use rocketmc_protocol::codec::var_int::VarInt;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::custom_sound::CustomSound;
use crate::entity::{
    Entity, EntityBase,
    ageable::AgeableMob,
    ai::behavior::{
        fleeing::{self, Flee},
        hunting::{self, Hunt},
        neutral::apply_targets,
    },
    ai::goal::{
        active_target::TargetCondition, beg::BegGoal, breed::BreedGoal,
        escape_danger::EscapeDangerGoal, follow_owner::FollowOwnerGoal,
        leap_at_target::LeapAtTargetGoal, look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal, melee_attack::MeleeAttackGoal,
        owner_hurt_by_target::OwnerHurtByTargetGoal, owner_hurt_target::OwnerHurtTargetGoal,
        revenge::RevengeGoal, sit_when_ordered_to::SitWhenOrderedToGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    ai::target_match::TargetMatch,
    mob::{
        Mob, MobEntity,
        neutral::{NeutralData, NeutralMob},
    },
    passive::{
        animal::Animal,
        llama::scares_wolves,
        tamable::{TamableAnimal, TamableData, is_untamed},
    },
    player::Player,
};
use crate::plugin::api::events::entity::entity_target::TargetReason;

const WOLF_SHAKE_DURATION_TICKS: i32 = 40;
const WOLF_SHAKE_SOUND_VOLUME: f32 = 0.4;
const WOLF_SHAKE_BEDROCK_SOUND: &str = "mob.wolf.shake";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WolfWetShakeState {
    is_wet: bool,
    is_shaking: bool,
    shake_ticks: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WolfWetShakeActions {
    started: bool,
    cancelled: bool,
    play_sound: bool,
}

/// Advances the water/shake state once. The first dry, grounded, idle tick is
/// tick one of the forty-tick animation, matching the server's AI tick cadence.
fn tick_wolf_wet_shake(
    mut state: WolfWetShakeState,
    in_water_or_rain: bool,
    navigator_idle: bool,
    on_ground: bool,
) -> (WolfWetShakeState, WolfWetShakeActions) {
    let mut actions = WolfWetShakeActions::default();
    if in_water_or_rain {
        state.is_wet = true;
        if state.is_shaking {
            state.is_shaking = false;
            state.shake_ticks = 0;
            actions.cancelled = true;
        }
        return (state, actions);
    }

    if state.is_wet && !state.is_shaking && navigator_idle && on_ground {
        state.is_shaking = true;
        state.shake_ticks = 0;
        actions.started = true;
    }

    if state.is_shaking {
        actions.play_sound = state.shake_ticks == 0;
        state.shake_ticks = state.shake_ticks.saturating_add(1);
        if state.shake_ticks >= WOLF_SHAKE_DURATION_TICKS {
            state.is_wet = false;
            state.is_shaking = false;
            state.shake_ticks = 0;
        }
    }

    (state, actions)
}

fn wolf_shake_pitch(first: f32, second: f32) -> f32 {
    (first - second).mul_add(0.2, 1.0)
}

const WOLF_PREY: TargetMatch =
    TargetMatch::AnyOf(&[&EntityType::SHEEP, &EntityType::RABBIT, &EntityType::FOX]);

const WOLF_FLEES: &[Flee] = &[Flee::new(3, TargetMatch::LLAMA_LIKE, 24.0, 1.5, 1.5)
    .when(is_untamed)
    .confirmed_by(scares_wolves)
    .dropping_target()];

const WOLF_HUNTS: &[Hunt] = &[
    Hunt::new(5, WOLF_PREY, false).when(TargetCondition::Untamed),
    hunting::baby_turtles(6, false).when(TargetCondition::Untamed),
    Hunt::new(7, TargetMatch::SKELETON_LIKE, false),
];

pub struct WolfEntity {
    pub mob_entity: MobEntity,
    pub variant: AtomicU8,
    pub sound_variant: AtomicU8,
    pub collar_color: AtomicU8,
    pub tamable_data: TamableData,
    pub ageable_data: crate::entity::ageable::AgeableData,
    pub neutral_data: NeutralData,
    /// Vanilla `isWet`: got rained on or swam, will shake once on dry ground.
    pub is_wet: std::sync::atomic::AtomicBool,
    /// Vanilla `isShaking` / `shakeAnim`: 0 when idle, counts ticks of the 40 tick shake.
    pub is_shaking: std::sync::atomic::AtomicBool,
    pub shake_ticks: std::sync::atomic::AtomicI32,
    /// Set while a hit is being routed into the wolf armor so the hurt
    /// sound hook can play the armor-damage sound (vanilla
    /// `Wolf.getHurtSound` picks `item.wolf_armor.damage` when the armor
    /// absorbs).
    armor_absorbing_hit: std::sync::atomic::AtomicBool,
}

impl WolfEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let wolf = Self {
            mob_entity,
            variant: AtomicU8::new(WolfVariant::Pale.id()),
            sound_variant: AtomicU8::new(WolfSoundVariant::Classic as u8),
            collar_color: AtomicU8::new(14), // Default to red
            tamable_data: TamableData::default(),
            ageable_data: crate::entity::ageable::AgeableData::default(),
            neutral_data: NeutralData::default(),
            is_wet: std::sync::atomic::AtomicBool::new(false),
            is_shaking: std::sync::atomic::AtomicBool::new(false),
            shake_ticks: std::sync::atomic::AtomicI32::new(0),
            armor_absorbing_hit: std::sync::atomic::AtomicBool::new(false),
        };
        let mob_arc = Arc::new(wolf);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            // Goal selector (matching Vanilla registerGoals):
            // 1: SwimGoal (FloatGoal)
            goal_selector.add_goal(1, Box::new(SwimGoal::default()));
            // 1: EscapeDangerGoal (TamableAnimalPanicGoal)
            goal_selector.add_goal(1, EscapeDangerGoal::new(1.5));
            // 2: SitWhenOrderedToGoal
            goal_selector.add_goal(2, Box::new(SitWhenOrderedToGoal::new()));
            // 3: WolfAvoidEntityGoal (Llama)
            fleeing::apply(goal_selector, WOLF_FLEES);
            // 4: LeapAtTargetGoal
            goal_selector.add_goal(4, Box::new(LeapAtTargetGoal::new(0.4)));
            // 5: MeleeAttackGoal
            goal_selector.add_goal(5, Box::new(MeleeAttackGoal::new(1.0, true)));
            // 6: FollowOwnerGoal
            goal_selector.add_goal(6, FollowOwnerGoal::new(1.0, 10.0, 2.0));
            // 7: BreedGoal
            goal_selector.add_goal(7, BreedGoal::new(1.0));
            // 8: WaterAvoidingRandomStrollGoal
            goal_selector.add_goal(8, Box::new(WanderAroundGoal::water_avoiding(1.0)));
            // 9: BegGoal
            goal_selector.add_goal(9, BegGoal::new(8.0));
            // 10: LookAtPlayer & RandomLookAround
            goal_selector.add_goal(
                10,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(10, Box::new(RandomLookAroundGoal::default()));
        };

        {
            let target_selector = &mob_arc.mob_entity.target_selector;

            // Target selector (matching Vanilla registerGoals):
            // 1: OwnerHurtByTargetGoal
            target_selector.add_goal(1, OwnerHurtByTargetGoal::new());
            // 2: OwnerHurtTargetGoal
            target_selector.add_goal(2, OwnerHurtTargetGoal::new());
            // 3: HurtByTargetGoal (RevengeGoal)
            target_selector.add_goal(3, Box::new(RevengeGoal::new(true).alerting_others()));
            // 4: NearestAttackableTarget (Player, angry only), 8: ResetUniversalAnger
            apply_targets(target_selector, &mob_arc.mob_entity, 4, 8, true);
            // 5, 6: NonTameRandomTarget (prey, baby turtle), 7: NearestAttackableTarget (AbstractSkeleton)
            hunting::apply(target_selector, &mob_arc.mob_entity, WOLF_HUNTS);
        };

        mob_arc
    }

    fn stop_and_forget_target(&self) {
        self.mob_entity
            .navigator
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .stop();
        self.set_mob_target(None, TargetReason::ForgotTarget);
    }

    pub fn get_tame_flags(&self) -> u8 {
        let mut flags = 0u8;
        if self.is_in_sitting_pose() {
            flags |= 0x01;
        }
        if self.is_tame() {
            flags |= 0x04;
        }
        flags
    }
}

impl AgeableMob for WolfEntity {
    fn get_ageable_data(&self) -> &crate::entity::ageable::AgeableData {
        &self.ageable_data
    }
}

impl Animal for WolfEntity {
    fn is_food(&self, item_stack: &ItemStack) -> bool {
        let item = item_stack.get_item();
        item.has_tag(&tag::Item::MINECRAFT_WOLF_FOOD) || item == &Item::BONE
    }
}

impl TamableAnimal for WolfEntity {
    fn get_tamable_data(&self) -> &TamableData {
        &self.tamable_data
    }
}

impl NeutralMob for WolfEntity {
    fn get_neutral_data(&self) -> &NeutralData {
        &self.neutral_data
    }

    fn anger_end_time_data(&self) -> Option<rocketmc_data::tracked_data::TrackedData> {
        Some(rocketmc_data::tracked_data::wolf::DATA_ANGER_END_TIME)
    }
}

impl Mob for WolfEntity {
    fn on_damage(&self, _damage_type: DamageType, _source: Option<&dyn EntityBase>) {
        self.order_to_sit(false);
    }

    /// Vanilla `Wolf.tick` / `Wolf.aiStep` wet handling: a wolf that left the water or rain shakes
    /// itself dry for 40 ticks (entity event 8 for the client animation, `wolf.shake` on the first tick);
    /// getting wet again cancels a shake in progress (event 56).
    fn mob_tick(&self, _caller: &dyn EntityBase) {
        use std::sync::atomic::Ordering::Relaxed;
        let entity = &self.mob_entity.living_entity.entity;
        if !entity.is_alive() {
            return;
        }
        let world = entity.world.load();
        let current_state = WolfWetShakeState {
            is_wet: self.is_wet.load(Relaxed),
            is_shaking: self.is_shaking.load(Relaxed),
            shake_ticks: self.shake_ticks.load(Relaxed),
        };
        let (next_state, actions) = tick_wolf_wet_shake(
            current_state,
            entity.is_in_water_or_rain(),
            self.is_navigator_idle(),
            entity.on_ground.load(Relaxed),
        );
        self.is_wet.store(next_state.is_wet, Relaxed);
        self.is_shaking.store(next_state.is_shaking, Relaxed);
        self.shake_ticks.store(next_state.shake_ticks, Relaxed);

        if actions.cancelled {
            world.send_entity_status(
                entity,
                EntityStatus::CancelShakeWetness,
                ActorEventID::ShakeWetnessStop,
            );
        }
        if actions.started {
            world.send_entity_status(
                entity,
                EntityStatus::ShakeWetness,
                ActorEventID::ShakeWetness,
            );
        }
        if actions.play_sound {
            let pitch = wolf_shake_pitch(rand::random::<f32>(), rand::random::<f32>());
            let position = entity.pos.load();
            self.play_entity_sound(Sound::EntityWolfShake, WOLF_SHAKE_SOUND_VOLUME, pitch);
            if !entity.is_silent() {
                world.play_bedrock_level_sound(WOLF_SHAKE_BEDROCK_SOUND, &position, 0);
            }
        }
    }

    fn can_shear_equipment(&self, player: &Player) -> bool {
        self.is_owned_by(&player.gameprofile.id)
    }

    fn mob_get_component(
        &self,
        component: rocketmc_data::data_component::DataComponent,
    ) -> Option<Box<dyn rocketmc_data::data_component_impl::DataComponentImpl>> {
        use rocketmc_data::data_component::DataComponent;
        use rocketmc_data::data_component_impl::{
            WolfCollarImpl, WolfSoundVariantImpl, WolfVariantImpl,
        };
        match component {
            DataComponent::WolfVariant => {
                let variant_id = u32::from(self.variant.load(Ordering::Relaxed));
                Some(Box::new(WolfVariantImpl {
                    value: self
                        .resolve_dynamic_entry_id("minecraft:wolf_variant", variant_id, |id| {
                            WolfVariant::all()
                                .get(id as usize)
                                .map_or("minecraft:pale", WolfVariant::asset_id)
                                .to_string()
                        })
                        .into(),
                }))
            }
            DataComponent::WolfSoundVariant => Some(Box::new(WolfSoundVariantImpl {
                value: format!(
                    "minecraft:{}",
                    WolfSoundVariant::from_id(self.sound_variant.load(Ordering::Relaxed))
                        .unwrap_or_default()
                        .to_name()
                )
                .into(),
            })),
            DataComponent::WolfCollar => Some(Box::new(WolfCollarImpl {
                value: rocketmc_data::dye_color::DyeColor::from(self.get_collar_color())
                    .name()
                    .into(),
            })),
            _ => None,
        }
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        let sound_variant = WolfSoundVariant::from_id(self.sound_variant.load(Ordering::Relaxed))
            .unwrap_or_default();
        self.play_entity_sound(sound_variant.step_sound(self.is_baby()), 0.15, 1.0);
    }

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn as_tamable(&self) -> Option<&dyn TamableAnimal> {
        Some(self)
    }

    fn as_neutral(&self) -> Option<&dyn NeutralMob> {
        Some(self)
    }

    fn mob_metadata(&self) -> Option<crate::entity::mob::MobMetadata> {
        let mut meta = crate::entity::mob::MobMetadata::new();
        if self.is_baby() {
            meta = meta.baby(true);
        }
        if self.is_tame() {
            meta = meta.tamed(true);
        }
        if self.is_in_sitting_pose() {
            meta = meta.sitting(true);
        }
        if self.is_angry() {
            meta = meta.angry(true);
        }
        meta = meta.collar_color(
            rocketmc_data::tracked_data::wolf::COLLAR_COLOR,
            rocketmc_data::dye_color::DyeColor::from(self.collar_color.load(Ordering::Relaxed)),
        );
        Some(meta)
    }

    fn can_attack_with_owner(&self, target: &dyn EntityBase, owner: &dyn EntityBase) -> bool {
        let target_entity = target.get_entity();
        let target_type = target_entity.entity_type;
        if *target_type == EntityType::CREEPER
            || *target_type == EntityType::GHAST
            || *target_type == EntityType::ARMOR_STAND
        {
            return false;
        }

        if *target_type == EntityType::WOLF {
            if let Some(target_mob) = target.get_mob()
                && let Some(tamable) = target_mob.as_tamable()
                && tamable.is_tame()
                && let Some(target_owner) = tamable.get_owner()
                && let Some(owner_player) = owner.get_player()
                && target_owner == owner_player.gameprofile.id
            {
                return false;
            }
            return true;
        }

        if *target_type == EntityType::PLAYER {
            if let Some(owner_player) = owner.get_player()
                && let Some(target_player) = target.get_player()
            {
                if owner_player.gameprofile.id == target_player.gameprofile.id {
                    return false;
                }
                let world = target_player.world();
                if !world.level_info.load().game_rules.pvp {
                    return false;
                }
            }
            return true;
        }

        !target.get_mob().is_some_and(Mob::is_tamed)
    }

    fn mob_hurt_server(
        &self,
        amount: f32,
        damage_type: DamageType,
        position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        cause: Option<&dyn EntityBase>,
    ) -> Option<bool> {
        // Vanilla `Wolf.actuallyHurt` + `canArmorAbsorb`: while wolf armor is
        // worn and the source does not bypass it (`#minecraft:bypasses_wolf_armor`),
        // the hit goes into the armor instead of the wolf's health. The hit
        // itself runs through the normal living-damage path with zero damage,
        // so the invulnerability window, hurt animation, knockback and plugin
        // events still apply, and `hurt_sound` plays the armor sound.
        let armor = self
            .body_armor_item()
            .filter(|armor| armor.item == &Item::WOLF_ARMOR)?;
        if damage_type.has_tag(&tag::DamageType::MINECRAFT_BYPASSES_WOLF_ARMOR) {
            return None;
        }

        let entity = self.get_entity();
        if entity.is_invulnerable_to(&damage_type, cause) {
            return Some(false);
        }

        // Vanilla `Wolf.hurtServer`: being hurt makes a sitting wolf stand up.
        self.set_ordered_to_sit(false);

        self.armor_absorbing_hit.store(true, Ordering::Relaxed);
        let damaged = self.mob_entity.living_entity.damage_with_context(
            self,
            0.0,
            damage_type,
            position,
            source,
            cause,
        );
        self.armor_absorbing_hit.store(false, Ordering::Relaxed);

        if damaged {
            // Vanilla moves `ceil(damage)` onto the armor (`hurtAndBreak`).
            self.damage_body_armor(armor, amount.ceil() as i32);
        }
        Some(damaged)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        let variant_id = u32::from(self.variant.load(Ordering::Relaxed));
        let variant_str =
            self.resolve_dynamic_entry_id("minecraft:wolf_variant", variant_id, |id| {
                WolfVariant::all()
                    .get(id as usize)
                    .map_or("minecraft:pale", WolfVariant::asset_id)
                    .to_string()
            });
        nbt.put_string("variant", variant_str);
        let sound_variant_id = u32::from(self.sound_variant.load(Ordering::Relaxed));
        let sound_variant_str =
            self.resolve_dynamic_entry_id("minecraft:wolf_sound_variant", sound_variant_id, |id| {
                let sound_variant = WolfSoundVariant::from_id(id as u8).unwrap_or_default();
                format!("minecraft:{}", sound_variant.to_name())
            });
        nbt.put_string("sound_variant", sound_variant_str);
        nbt.put_byte(
            "CollarColor",
            self.collar_color.load(Ordering::Relaxed) as i8,
        );
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(variant_str) = nbt.get_string("variant")
            && let Some(id) =
                self.resolve_dynamic_raw_id("minecraft:wolf_variant", variant_str, |n| {
                    WolfVariant::from_name(n).map(|v| u32::from(v.id()))
                })
        {
            self.set_variant_id(id as u8);
        }
        if let Some(sound_str) = nbt.get_string("sound_variant")
            && let Some(id) =
                self.resolve_dynamic_raw_id("minecraft:wolf_sound_variant", sound_str, |n| {
                    WolfSoundVariant::from_name(n).map(|v| v as u32)
                })
        {
            self.set_sound_variant_id(id as u8);
        }
        if let Some(collar) = nbt.get_byte("CollarColor") {
            self.collar_color.store(collar as u8, Ordering::Relaxed);
        } else if let Some(collar_int) = nbt.get_int("CollarColor") {
            self.collar_color.store(collar_int as u8, Ordering::Relaxed);
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn mob_set_variant_name(&self, name: &str) {
        if let Some(id) = self.resolve_dynamic_raw_id("minecraft:wolf_variant", name, |n| {
            WolfVariant::from_name(n).map(|v| u32::from(v.id()))
        }) {
            self.set_variant_id(id as u8);
        }
    }

    fn mob_set_sound_variant_name(&self, name: &str) {
        if let Some(id) = self.resolve_dynamic_raw_id("minecraft:wolf_sound_variant", name, |n| {
            WolfSoundVariant::from_name(n).map(|v| v as u32)
        }) {
            self.set_sound_variant_id(id as u8);
        }
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if is_baby {
            entity.set_synced_data(rocketmc_data::tracked_data::wolf::BABY_ID, true);
        }
        entity.set_synced_data(
            rocketmc_data::tracked_data::wolf::TAMEABLE_FLAGS,
            self.get_tame_flags(),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::wolf::COLLAR_COLOR,
            VarInt(self.collar_color.load(Ordering::Relaxed) as i32),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::wolf::WOLF_VARIANT_ID,
            VarInt(self.variant.load(Ordering::Relaxed) as i32),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::wolf::DATA_SOUND_VARIANT_ID,
            VarInt(self.sound_variant.load(Ordering::Relaxed) as i32),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::wolf::OWNER_UUID,
            self.get_owner(),
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        let item = item_stack.get_item();
        if self.is_tame() {
            if self.is_food(item_stack)
                && self.mob_entity.living_entity.health.load()
                    < self.mob_entity.living_entity.get_max_health()
            {
                item_stack.decrement_unless_creative(player.gamemode.load(), 1);
                self.mob_entity.living_entity.heal(2.0);
                return true;
            }

            // Vanilla `Wolf.mobInteract`: only the owner can dye the collar,
            // and only items in `#minecraft:wolf_collar_dyes` count.
            if item.has_tag(&tag::Item::MINECRAFT_WOLF_COLLAR_DYES)
                && self.is_owned_by(&player.gameprofile.id)
                && let Some(dye) =
                    item_stack.get_data_component::<rocketmc_data::data_component_impl::DyeImpl>()
                && dye.color.id() != self.get_collar_color()
            {
                self.set_collar_color(dye.color.id());
                item_stack.decrement_unless_creative(player.gamemode.load(), 1);
                return true;
            }

            let owned = self.is_owned_by(&player.gameprofile.id);

            // Vanilla `Wolf.mobInteract`: the owner can equip body armor
            // (wolf armor) on a fully grown wolf with an empty body slot.
            // `set_item_slot` does not play the equip sound the way vanilla
            // `LivingEntity.onEquipItem` does, so it is played here.
            if self.is_equippable_in_slot(item_stack, &EquipmentSlot::BODY)
                && !self.is_wearing_body_armor()
                && owned
                && !self.is_baby()
            {
                let equip_sound = item_stack
                    .get_data_component::<EquippableImpl>()
                    .map(|equippable| equippable.equip_sound.clone());
                let equipped = item_stack.split_unless_creative(player.gamemode.load(), 1);
                self.mob_entity
                    .set_item_slot_and_drop_when_killed(&EquipmentSlot::BODY, equipped);
                let entity = self.get_entity();
                let world = entity.world.load();
                if !entity.is_silent()
                    && let Some(equip_sound) = equip_sound
                {
                    world.play_sound_event(
                        &equip_sound,
                        SoundCategory::Neutral,
                        &entity.pos.load(),
                    );
                }
                world.emit_game_event(GameEvent::Equip.name(), entity.pos.load());
                return true;
            }

            // Vanilla `Wolf.mobInteract`: repairing worn, damaged wolf armor
            // with a valid repair item (armadillo scutes) is only possible
            // while the wolf sits, by its owner. Vanilla shrinks the repair
            // item even in Creative and repairs 1/8 of the max damage.
            if self.is_in_sitting_pose()
                && self.is_wearing_body_armor()
                && owned
                && let Some(mut armor) = self.body_armor_item()
                && armor.get_damage() > 0
                && Self::is_valid_repair_item(&armor, item)
            {
                item_stack.decrement(1);
                let entity = self.get_entity();
                let world = entity.world.load();
                world.play_sound(
                    Sound::ItemWolfArmorRepair,
                    SoundCategory::Neutral,
                    &entity.pos.load(),
                );
                let repair_unit = (f64::from(armor.get_max_damage().unwrap_or(64)) * 0.125) as i32;
                let new_damage = (armor.get_damage() - repair_unit).max(0);
                armor.set_damage(new_damage);
                self.mob_entity.set_item_slot(&EquipmentSlot::BODY, armor);
                return true;
            }

            // Vanilla super chain: `Animal.mobInteract` (breed / feed
            // babies) then leash handling.
            let parent_interaction = self.animal_interact(player, item_stack);
            if !parent_interaction {
                // The vanilla super chain also reaches
                // `AgeableMob.mobInteract` (golden dandelion age lock)
                // before the sit toggle.
                if self.ageable_interact(player, item_stack) {
                    return true;
                }
                if owned {
                    if self.order_to_sit(!self.is_ordered_to_sit()) {
                        self.stop_and_forget_target();
                    }
                    return true;
                }
            }
            return parent_interaction;
        } else if item == &Item::BONE && !self.mob_entity.is_attacking() {
            item_stack.decrement_unless_creative(player.gamemode.load(), 1);
            let mut rng = rand::rng();
            if rng.random_range(0..3) == 0 && self.approve_taming(player) {
                TamableAnimal::tame(self, player.gameprofile.id);
                self.stop_and_forget_target();
                self.set_ordered_to_sit(true);
                self.spawn_taming_particles(true);
            } else {
                self.spawn_taming_particles(false);
            }
            return true;
        }

        self.animal_interact(player, item_stack)
    }
}

impl CustomSound for WolfEntity {
    fn death_sound(&self) -> Option<rocketmc_data::sound::Sound> {
        let is_baby = self.is_baby();
        let sound_variant = WolfSoundVariant::from_id(self.sound_variant.load(Ordering::Relaxed))
            .unwrap_or_default();
        Some(sound_variant.death_sound(is_baby))
    }

    fn hurt_sound(&self) -> Option<rocketmc_data::sound::Sound> {
        // Vanilla `Wolf.getHurtSound`: the armor-damage sound replaces the
        // wolf's hurt sound while the armor absorbs the hit.
        if self.armor_absorbing_hit.load(Ordering::Relaxed) {
            return Some(Sound::ItemWolfArmorDamage);
        }
        let is_baby = self.is_baby();
        let sound_variant = WolfSoundVariant::from_id(self.sound_variant.load(Ordering::Relaxed))
            .unwrap_or_default();
        Some(sound_variant.hurt_sound(is_baby))
    }
}

impl WolfEntity {
    /// Vanilla `Wolf.actuallyHurt` armor branch: `hurtAndBreak` moves the
    /// damage onto the armor, and a crackiness stage change plays the crack
    /// sound plus 20 armadillo-scute item particles.
    fn damage_body_armor(&self, mut armor: ItemStack, amount: i32) {
        let entity = self.get_entity();
        let world = entity.world.load();
        let damage_before = armor.get_damage();
        let max_damage = armor.get_max_damage().unwrap_or(1).max(1);
        let new_damage = (damage_before + amount).min(max_damage);
        armor.set_damage(new_damage);
        self.mob_entity
            .set_item_slot(&EquipmentSlot::BODY, armor.clone());

        let before_stage =
            crate::entity::crackiness::Crackiness::WOLF_ARMOR.by_damage(damage_before, max_damage);
        let after_stage =
            crate::entity::crackiness::Crackiness::WOLF_ARMOR.by_damage(new_damage, max_damage);
        if before_stage != after_stage {
            world.play_sound(
                Sound::ItemWolfArmorCrack,
                SoundCategory::Neutral,
                &entity.pos.load(),
            );
            let pos = entity.pos.load() + Vector3::new(0.0, 1.0, 0.0);
            let mut particle_data = Vec::new();
            if ItemStackSerializer::from(ItemStack::new(1, &Item::ARMADILLO_SCUTE))
                .write(&mut particle_data)
                .is_ok()
            {
                for player in world.get_nearby_players(pos, 16.0) {
                    player.spawn_particle_with_data(
                        pos,
                        Vector3::new(0.2, 0.1, 0.2),
                        0.1,
                        20,
                        Particle::Item,
                        &particle_data,
                    );
                }
            }
        }
    }

    /// Vanilla `Mob.isWearingBodyArmor`: a non-empty body equipment slot.
    fn is_wearing_body_armor(&self) -> bool {
        !self.mob_entity.is_slot_empty(&EquipmentSlot::BODY)
    }

    /// The equipped body armor, if any.
    fn body_armor_item(&self) -> Option<ItemStack> {
        let stack = self
            .mob_entity
            .living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .equipment
            .get(&EquipmentSlot::BODY)?
            .clone();
        (!stack.is_empty()).then_some(stack)
    }

    /// Vanilla `ItemStack.isValidRepairItem`: the armor's `minecraft:repairable`
    /// component lists the items (or tag) that can repair it.
    fn is_valid_repair_item(armor: &ItemStack, repair_item: &Item) -> bool {
        armor
            .get_data_component::<RepairableImpl>()
            .is_some_and(|repairable| match &repairable.items {
                IDSet::Tag(tag) => repair_item.is_tagged_with(tag).unwrap_or(false),
                IDSet::IDs(ids) => ids.iter().any(|id| id.id == repair_item.id),
            })
    }

    pub fn get_collar_color(&self) -> u8 {
        self.collar_color.load(Ordering::Relaxed)
    }

    pub fn set_collar_color(&self, color: u8) {
        self.collar_color.store(color, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::wolf::COLLAR_COLOR,
            VarInt(color as i32),
        );
    }

    pub fn set_variant(&self, variant: WolfVariant) {
        self.set_variant_id(variant.id());
    }

    pub fn set_variant_id(&self, raw_id: u8) {
        self.variant.store(raw_id, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::wolf::WOLF_VARIANT_ID,
            VarInt(i32::from(raw_id)),
        );
    }

    pub fn set_sound_variant(&self, sound_variant: WolfSoundVariant) {
        self.set_sound_variant_id(sound_variant as u8);
    }

    pub fn set_sound_variant_id(&self, raw_id: u8) {
        self.sound_variant.store(raw_id, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::wolf::DATA_SOUND_VARIANT_ID,
            VarInt(i32::from(raw_id)),
        );
    }
}

#[cfg(test)]
mod wet_shake_tests {
    use rocketmc_data::entity::EntityStatus;
    use rocketmc_protocol::bedrock::server::ActorEventID;

    use super::{
        WOLF_SHAKE_BEDROCK_SOUND, WOLF_SHAKE_DURATION_TICKS, WOLF_SHAKE_SOUND_VOLUME,
        WolfWetShakeState, tick_wolf_wet_shake, wolf_shake_pitch,
    };

    #[test]
    fn wet_wolf_starts_shaking_only_when_dry_idle_and_grounded() {
        let wet = WolfWetShakeState {
            is_wet: true,
            ..WolfWetShakeState::default()
        };
        let (waiting, waiting_actions) = tick_wolf_wet_shake(wet, false, false, true);
        assert_eq!(waiting, wet);
        assert!(!waiting_actions.started);
        let (airborne, airborne_actions) = tick_wolf_wet_shake(waiting, false, true, false);
        assert_eq!(airborne, wet);
        assert!(!airborne_actions.started);

        let (shaking, actions) = tick_wolf_wet_shake(airborne, false, true, true);
        assert!(actions.started);
        assert!(actions.play_sound);
        assert_eq!(shaking.shake_ticks, 1);
        assert!(shaking.is_wet && shaking.is_shaking);
        assert_eq!(EntityStatus::ShakeWetness as u8, 8);
        assert_eq!(ActorEventID::ShakeWetness as u8, 8);
    }

    #[test]
    fn wolf_shake_finishes_after_exactly_forty_state_ticks() {
        let mut state = WolfWetShakeState {
            is_wet: true,
            ..WolfWetShakeState::default()
        };
        let (next, actions) = tick_wolf_wet_shake(state, false, true, true);
        state = next;
        assert!(actions.started && actions.play_sound);
        for tick in 1..WOLF_SHAKE_DURATION_TICKS {
            let (next, actions) = tick_wolf_wet_shake(state, false, true, true);
            state = next;
            assert!(!actions.started && !actions.cancelled && !actions.play_sound);
            assert_eq!(state.is_shaking, tick < WOLF_SHAKE_DURATION_TICKS - 1);
        }
        assert_eq!(state, WolfWetShakeState::default());
    }

    #[test]
    fn getting_wet_cancels_a_shake_and_resets_its_timer() {
        let shaking = WolfWetShakeState {
            is_wet: true,
            is_shaking: true,
            shake_ticks: 17,
        };
        let (cancelled, actions) = tick_wolf_wet_shake(shaking, true, true, true);
        assert!(actions.cancelled);
        assert!(!actions.started && !actions.play_sound);
        assert_eq!(
            cancelled,
            WolfWetShakeState {
                is_wet: true,
                is_shaking: false,
                shake_ticks: 0,
            }
        );
        assert_eq!(EntityStatus::CancelShakeWetness as u8, 56);
        assert_eq!(ActorEventID::ShakeWetnessStop as u8, 79);
    }

    #[test]
    fn wolf_shake_pitch_and_edition_sound_values_match_vanilla() {
        assert!((0.8..=1.2).contains(&wolf_shake_pitch(0.0, 1.0)));
        assert!((0.8..=1.2).contains(&wolf_shake_pitch(1.0, 0.0)));
        assert_eq!(wolf_shake_pitch(0.5, 0.5), 1.0);
        assert_eq!(WOLF_SHAKE_SOUND_VOLUME, 0.4);
        assert_eq!(WOLF_SHAKE_BEDROCK_SOUND, "mob.wolf.shake");
    }
}
