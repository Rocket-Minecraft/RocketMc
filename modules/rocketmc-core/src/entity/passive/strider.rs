use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Weak};

use rocketmc_data::BlockState;
use rocketmc_data::attributes::Attributes;
use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::Sound;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;

use crate::entity::{
    Entity, EntityBase,
    ageable::{AgeableData, AgeableMob},
    ai::goal::{
        breed::BreedGoal, escape_danger::EscapeDangerGoal, follow_parent::FollowParentGoal,
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal, swim::SwimGoal,
        tempt::TemptGoal, wander_around::WanderAroundGoal,
    },
    custom_sound::CustomSound,
    item_steerable::{ItemBasedSteering, ItemSteerable},
    mob::{Mob, MobEntity, equipment::equip_on_target},
    passive::animal::Animal,
    player::Player,
};

const TEMPT_ITEMS: &[&Item] = &[&Item::WARPED_FUNGUS, &Item::WARPED_FUNGUS_ON_A_STICK];
const SUFFOCATING_MODIFIER_ID: &str = "minecraft:strider_suffocating";
const SUFFOCATING_SPEED_MODIFIER: f64 = -0.34;
const HAPPY_SOUND_INTERVAL_MIN: i32 = 40;
const HAPPY_SOUND_INTERVAL_MAX: i32 = 100;

const fn should_suffocate(in_lava: bool, vehicle_is_strider_in_lava: bool) -> bool {
    !in_lava && !vehicle_is_strider_in_lava
}

const fn strider_ambient_sound(suffocating: bool) -> Sound {
    if suffocating {
        Sound::EntityStriderRetreat
    } else {
        Sound::EntityStriderAmbient
    }
}

const fn tick_happy_sound_cooldown(
    tempting: bool,
    cooldown: i32,
    next_interval: i32,
) -> (bool, i32) {
    if !tempting {
        (false, 0)
    } else if cooldown > 1 {
        (false, cooldown - 1)
    } else {
        (true, next_interval)
    }
}

pub struct StriderEntity {
    pub mob_entity: MobEntity,
    pub ageable_data: AgeableData,
    pub steering: ItemBasedSteering,
    pub suffocating: AtomicBool,
    happy_sound_cooldown: AtomicI32,
}

impl StriderEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let strider = Self {
            mob_entity,
            ageable_data: AgeableData::default(),
            steering: ItemBasedSteering::default(),
            suffocating: AtomicBool::new(false),
            happy_sound_cooldown: AtomicI32::new(0),
        };
        let mob_arc = Arc::new(strider);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(1, EscapeDangerGoal::new(1.65));
            goal_selector.add_goal(2, BreedGoal::new(1.0));
            goal_selector.add_goal(3, Box::new(TemptGoal::new(1.4, TEMPT_ITEMS, false)));
            goal_selector.add_goal(4, Box::new(FollowParentGoal::new(1.1)));
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 6.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));
        };

        mob_arc
    }

    #[must_use]
    pub fn is_suffocating(&self) -> bool {
        self.suffocating.load(Ordering::Relaxed)
    }

    /// Fires [`StriderTemperatureChangeEvent`]; `false` means a handler cancelled the change.
    ///
    /// [`StriderTemperatureChangeEvent`]: crate::plugin::api::events::entity::strider_temperature_change::StriderTemperatureChangeEvent
    fn temperature_change_allowed(&self, is_shivering: bool) -> bool {
        let entity = self.get_entity();
        let Some(server) = entity.get_server() else {
            return true;
        };
        let mut event = crate::plugin::api::events::entity::strider_temperature_change::StriderTemperatureChangeEvent::new(
            entity.entity_id,
            is_shivering,
        );
        server.plugin_manager.fire_blocking(&server, &mut event);
        !event.cancelled
    }

    pub fn set_suffocating(&self, suffocating: bool) {
        if self.suffocating.swap(suffocating, Ordering::Relaxed) == suffocating {
            return;
        }
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::strider::DATA_SUFFOCATING,
            suffocating,
        );
        let living = &self.mob_entity.living_entity;
        living.update_attribute(&Attributes::MOVEMENT_SPEED, |speed| {
            speed.remove_modifier(SUFFOCATING_MODIFIER_ID);
            if suffocating {
                speed.add_or_replace_modifier(crate::entity::attributes::Modifier {
                    id: SUFFOCATING_MODIFIER_ID.to_string(),
                    amount: SUFFOCATING_SPEED_MODIFIER,
                    operation: crate::entity::attributes::ModifierOperation::MultiplyTotal,
                });
            }
        });
        crate::entity::attributes::send_attribute_updates_for_living(
            living,
            vec![Attributes::MOVEMENT_SPEED],
        );
    }
}

impl CustomSound for StriderEntity {
    fn death_sound(&self) -> Option<Sound> {
        Some(Sound::EntityStriderDeath)
    }

    fn hurt_sound(&self) -> Option<Sound> {
        Some(Sound::EntityStriderHurt)
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some("mob.strider.death")
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some("mob.strider.hurt")
    }
}

impl AgeableMob for StriderEntity {
    fn get_ageable_data(&self) -> &AgeableData {
        &self.ageable_data
    }

    fn default_baby_spawn_chance(&self) -> f32 {
        crate::entity::ageable::STRIDER_BABY_SPAWN_CHANCE
    }
}

impl Animal for StriderEntity {
    fn play_eating_sound(&self) {
        self.make_sound(Sound::EntityStriderEat);
    }

    fn is_food(&self, item_stack: &ItemStack) -> bool {
        item_stack.item.has_tag(&tag::Item::MINECRAFT_STRIDER_FOOD)
            || item_stack.item == &Item::WARPED_FUNGUS
    }
}

impl Mob for StriderEntity {
    /// Vanilla `Strider.getAmbientSound`: a cold (suffocating) strider retreats.
    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(strider_ambient_sound(self.is_suffocating()))
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let entity = self.get_entity();
        let in_lava = entity.touching_lava.load(Ordering::Relaxed);
        let vehicle_is_strider_in_lava = entity.get_vehicle().is_some_and(|vehicle| {
            let vehicle_entity = vehicle.get_entity();
            vehicle_entity.entity_type == &EntityType::STRIDER
                && vehicle_entity.touching_lava.load(Ordering::Relaxed)
        });
        let suffocating = should_suffocate(in_lava, vehicle_is_strider_in_lava);
        // A cancelled change keeps the old state, so the event fires again next tick.
        if suffocating == self.is_suffocating() || self.temperature_change_allowed(suffocating) {
            self.set_suffocating(suffocating);
        }
        use rand::RngExt;

        let tempting = self.mob_entity.goals_selector.is_running::<TemptGoal>();
        let cooldown = self.happy_sound_cooldown.load(Ordering::Relaxed);
        let next_interval = if tempting && cooldown <= 1 {
            self.get_random()
                .random_range(HAPPY_SOUND_INTERVAL_MIN..=HAPPY_SOUND_INTERVAL_MAX)
        } else {
            0
        };
        let (play_happy_sound, next_cooldown) =
            tick_happy_sound_cooldown(tempting, cooldown, next_interval);
        self.happy_sound_cooldown
            .store(next_cooldown, Ordering::Relaxed);
        if play_happy_sound {
            self.play_entity_sound(Sound::EntityStriderHappy, 1.0, 1.0);
            if !entity.is_silent() {
                entity.world.load().play_bedrock_level_sound(
                    "mob.strider.tempt",
                    &entity.pos.load(),
                    0,
                );
            }
        }
    }

    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn mob_metadata(&self) -> Option<crate::entity::mob::MobMetadata> {
        let mut metadata = crate::entity::mob::MobMetadata::new();
        if self.is_baby() {
            metadata = metadata.baby(true);
        }
        metadata = metadata.shivering(self.is_suffocating());
        Some(metadata)
    }

    /// Vanilla `Strider.finalizeSpawn`: 1/30 a zombified piglin jockey on a saddled strider (when
    /// monsters spawn), else 1/10 a baby strider jockey. Both jockeys set the group's baby chance
    /// to 0, otherwise the group keeps the default 0.5.
    fn finalize_spawn(
        &self,
        world: &Arc<crate::world::World>,
        reason: crate::entity::mob::spawn::EntitySpawnReason,
        group_data: Option<crate::entity::mob::spawn::SpawnGroupData>,
    ) -> Option<crate::entity::mob::spawn::SpawnGroupData> {
        use crate::entity::mob::spawn::{EntitySpawnReason, SpawnGroupData, finalize_spawn};
        use rand::RngExt;

        if self.is_baby() {
            return self.default_finalize_spawn(world, group_data);
        }

        let entity = self.get_entity();
        let pos = entity.pos.load();
        let mut rng = rand::rng();
        let mut group_data = group_data;
        let jockey_group = || SpawnGroupData::Ageable {
            group_size: 0,
            should_spawn_baby: true,
            baby_spawn_chance: 0.0,
        };

        if rng.random_range(0..30) == 0 {
            if world.level_info.load().game_rules.spawn_monsters {
                let rider = crate::entity::r#type::from_type(
                    &EntityType::ZOMBIFIED_PIGLIN,
                    pos,
                    world,
                    uuid::Uuid::new_v4(),
                );
                rider.get_entity().set_rotation(entity.yaw.load(), 0.0);
                finalize_spawn(&rider, world, EntitySpawnReason::Jockey, None);
                if let Some(rider_mob) = rider.get_mob() {
                    rider_mob.get_mob_entity().set_item_slot(
                        &EquipmentSlot::MAIN_HAND,
                        ItemStack::new(1, &Item::WARPED_FUNGUS_ON_A_STICK),
                    );
                }
                self.mob_entity.add_pending_rider(rider);
                self.mob_entity.set_item_slot_and_drop_when_killed(
                    &EquipmentSlot::SADDLE,
                    ItemStack::new(1, &Item::SADDLE),
                );
                group_data = Some(jockey_group());
            }
        } else if rng.random_range(0..10) == 0 {
            let baby = crate::entity::r#type::from_type(
                &EntityType::STRIDER,
                pos,
                world,
                uuid::Uuid::new_v4(),
            );
            baby.get_entity().set_rotation(entity.yaw.load(), 0.0);
            if let Some(ageable) = baby.get_mob().and_then(|mob| mob.as_ageable()) {
                ageable.set_baby(true);
            }
            finalize_spawn(&baby, world, EntitySpawnReason::Jockey, None);
            self.mob_entity.add_pending_rider(baby);
            group_data = Some(jockey_group());
        } else {
            group_data = Some(SpawnGroupData::Ageable {
                group_size: 0,
                should_spawn_baby: true,
                baby_spawn_chance: 0.5,
            });
        }

        let _ = reason;
        self.default_finalize_spawn(world, group_data)
    }

    fn can_dispenser_equip_into_slot(&self, slot: &EquipmentSlot) -> bool {
        *slot == EquipmentSlot::SADDLE || self.mob_entity.can_pick_up_loot()
    }

    fn mob_controlling_passenger(&self) -> Option<Arc<dyn EntityBase>> {
        self.saddled_controlling_passenger(Some(&Item::WARPED_FUNGUS_ON_A_STICK))
    }

    fn play_ambient_sound(&self) {
        let entity = self.get_entity();
        if let Some(sound) = self.get_ambient_sound() {
            self.make_sound(sound);
        }
        if !entity.is_silent() {
            entity.world.load().play_bedrock_level_sound(
                if self.is_suffocating() {
                    "mob.strider.panic"
                } else {
                    "mob.strider.idle"
                },
                &entity.pos.load(),
                0,
            );
        }
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        let in_lava = self.get_entity().touching_lava.load(Ordering::Relaxed);
        let sound = if in_lava {
            Sound::EntityStriderStepLava
        } else {
            Sound::EntityStriderStep
        };
        self.play_entity_sound(sound, 1.0, 1.0);
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity.world.load().play_bedrock_level_sound(
                if in_lava {
                    "mob.strider.step_lava"
                } else {
                    "mob.strider.step"
                },
                &entity.pos.load(),
                0,
            );
        }
    }

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        self.write_ageable_nbt(nbt);
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.read_ageable_nbt(nbt);
        self.mob_entity
            .read_legacy_saddle(nbt.get_bool("Saddle") == Some(true));
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn get_item_steerable(&self) -> Option<&dyn ItemSteerable> {
        Some(self)
    }

    fn can_use_slot(&self, slot: &EquipmentSlot) -> bool {
        *slot != EquipmentSlot::SADDLE
            || (self.mob_entity.living_entity.entity.is_alive() && !self.is_baby())
    }

    fn get_equip_sound(&self, slot: &EquipmentSlot) -> Option<Sound> {
        (*slot == EquipmentSlot::SADDLE).then_some(Sound::EntityStriderSaddle)
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if is_baby {
            entity.set_synced_data(rocketmc_data::tracked_data::strider::DATA_BABY_ID, true);
        }
        entity.set_synced_data(
            rocketmc_data::tracked_data::strider::DATA_SUFFOCATING,
            self.is_suffocating(),
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        if !self.is_food(item_stack)
            && self.is_saddled()
            && !self.get_entity().has_passengers()
            && !player.get_entity().is_sneaking()
        {
            let world = player.world();
            let ent = &self.mob_entity.living_entity.entity;
            if let Some(vehicle) = world.get_entity_by_id(ent.entity_id)
                && let Some(passenger) = world.get_player_by_id(player.entity_id())
            {
                ent.add_passenger(vehicle, passenger as Arc<dyn EntityBase>);
            }
            return true;
        }

        if self.animal_interact(player, item_stack) {
            return true;
        }
        self.is_equippable_in_slot(item_stack, &EquipmentSlot::SADDLE)
            && equip_on_target(self, player, item_stack)
    }
}

impl ItemSteerable for StriderEntity {
    fn boost(&self) -> bool {
        self.steering.boost()
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SUFFOCATING_SPEED_MODIFIER, should_suffocate, strider_ambient_sound,
        tick_happy_sound_cooldown,
    };
    use rocketmc_data::sound::Sound;

    #[test]
    fn strider_temperature_respects_lava_and_strider_mount() {
        assert!(!should_suffocate(true, false));
        assert!(!should_suffocate(false, true));
        assert!(should_suffocate(false, false));
    }

    #[test]
    fn cold_speed_modifier_slows_without_replacing_base_speed() {
        assert!(SUFFOCATING_SPEED_MODIFIER < 0.0);
        assert!(SUFFOCATING_SPEED_MODIFIER > -1.0);
    }

    #[test]
    fn strider_ambient_sound_tracks_warm_and_cold_state() {
        assert_eq!(strider_ambient_sound(false), Sound::EntityStriderAmbient);
        assert_eq!(strider_ambient_sound(true), Sound::EntityStriderRetreat);
    }

    #[test]
    fn happy_sound_cooldown_only_ticks_while_tempted() {
        assert_eq!(tick_happy_sound_cooldown(false, 12, 60), (false, 0));
        assert_eq!(tick_happy_sound_cooldown(true, 2, 60), (false, 1));
        assert_eq!(tick_happy_sound_cooldown(true, 1, 60), (true, 60));
        assert_eq!(tick_happy_sound_cooldown(true, 0, 60), (true, 60));
    }
}
