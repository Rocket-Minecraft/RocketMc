use crossbeam::atomic::AtomicCell;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicI32, Ordering},
};
use uuid::Uuid;

use rocketmc_data::BlockState;
use rocketmc_data::entity::EntityType;
use rocketmc_data::{
    attributes::Attributes,
    data_component_impl::EquipmentSlot,
    effect::StatusEffect,
    entity::EntityStatus,
    item::Item,
    item_stack::ItemStack,
    particle::Particle,
    potion::Effect,
    sound::{Sound, SoundCategory},
    tag::{self, Taggable},
};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::bedrock::server::ActorEventID;
use rocketmc_protocol::java::server::play::SPlayerInput;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::passive::abstract_horse::bedrock_equip_slots_nbt;
use crate::entity::{
    Entity, EntityBase,
    ageable::AgeableMob,
    ai::{
        behavior::hunting::{self, Hunt},
        goal::{melee_attack::MeleeAttackGoal, revenge::RevengeGoal},
        target_match::TargetMatch,
    },
    custom_sound::CustomSound,
    mob::{
        Mob, MobEntity,
        equipment::{EquipmentSlotContainer, equip_on_target},
    },
    passive::{ageable_water_creature::AgeableWaterCreature, animal::Animal},
    player::Player,
};
use rocketmc_inventory::Inventory;
use rocketmc_inventory::inventory::SimpleInventory;
use rocketmc_inventory::mount_screen_handler::{
    MountScreenHandler, NautilusInventoryScreenHandler,
};

pub struct NautilusEntity {
    pub mob_entity: MobEntity,
    pub ageable_data: crate::entity::ageable::AgeableData,
    pub is_tame: AtomicBool,
    pub owner: AtomicCell<Option<Uuid>>,
    pub is_dashing: AtomicBool,
    pub dash_ticks: AtomicI32,
    pub dash_cooldown: AtomicI32,
    pub inventory: Mutex<Vec<ItemStack>>,
    jump_was_pressed: AtomicBool,
}

impl NautilusEntity {
    fn consume_food_item(player: &Player, item_stack: &mut ItemStack) {
        let is_fish_bucket = item_stack
            .item
            .has_tag(&tag::Item::MINECRAFT_NAUTILUS_BUCKET_FOOD);
        let game_mode = player.gamemode.load();
        item_stack.decrement_unless_creative(game_mode, 1);
        if is_fish_bucket && game_mode != rocketmc_util::GameMode::Creative {
            let mut empty_bucket = ItemStack::new(1, &Item::BUCKET);
            if !player.inventory.insert_stack_anywhere(&mut empty_bucket)
                && !empty_bucket.is_empty()
            {
                player
                    .world()
                    .drop_stack(&player.position().to_block_pos(), empty_bucket);
            }
        }
    }

    const fn healing_from_food(item: &Item) -> f32 {
        if item.id == Item::COOKED_SALMON.id {
            12.0
        } else if item.id == Item::COOKED_COD.id {
            10.0
        } else if item.id == Item::COD.id
            || item.id == Item::COD_BUCKET.id
            || item.id == Item::SALMON.id
            || item.id == Item::SALMON_BUCKET.id
        {
            4.0
        } else {
            2.0
        }
    }

    fn nautilus_is_unridden(mob: &dyn Mob) -> bool {
        !mob.get_entity().has_passengers()
    }

    /// Converts the rider's buttons and look pitch into local swimming input.
    fn passenger_swim_input(input: i8, pitch_degrees: f32) -> Vector3<f64> {
        let forward = f64::from((input & SPlayerInput::FORWARD != 0) as i8)
            - f64::from((input & SPlayerInput::BACKWARD != 0) as i8);
        let strafe = f64::from((input & SPlayerInput::RIGHT != 0) as i8)
            - f64::from((input & SPlayerInput::LEFT != 0) as i8);
        // Jump is reserved for the Nautilus dash; sneak is the downward swim input.
        let vertical = -f64::from((input & SPlayerInput::SNEAK != 0) as i8);
        let pitch = f64::from(pitch_degrees).to_radians();
        Vector3::new(
            strafe,
            vertical - forward * pitch.sin(),
            forward * pitch.cos(),
        )
    }

    fn start_rider_dash(&self, player: &Player) {
        let entity = self.get_entity();
        if !entity.touching_water.load(Ordering::Relaxed)
            || self.dash_cooldown.load(Ordering::Relaxed) > 0
        {
            return;
        }
        let rider = player.get_entity();
        let yaw = f64::from(rider.yaw.load()).to_radians();
        let pitch = f64::from(rider.pitch.load()).to_radians();
        let direction = Vector3::new(
            -yaw.sin() * pitch.cos(),
            -pitch.sin(),
            yaw.cos() * pitch.cos(),
        );
        entity.set_velocity(direction.normalize() * 1.15 + Vector3::new(0.0, 0.08, 0.0));
        self.set_dashing(true);
        self.dash_ticks.store(10, Ordering::Relaxed);
        self.dash_cooldown.store(40, Ordering::Relaxed);
        entity.world.load().play_sound(
            self.get_dash_sound(),
            SoundCategory::Neutral,
            &entity.pos.load(),
        );
    }

    pub fn new(entity: Entity) -> Arc<Self> {
        let mut mob_entity = MobEntity::new(entity);
        // A swimming mount: smooth-swimming move/look controls and water
        // navigation, like the dolphin.
        *mob_entity
            .move_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Box::new(
            crate::entity::ai::control::smooth_swimming_move_control::SmoothSwimmingMoveControl::new(
                85,
                10,
                0.02,
                0.1,
                true,
            ),
        );
        *mob_entity
            .look_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Box::new(
            crate::entity::ai::control::smooth_swimming_look_control::SmoothSwimmingLookControl::new(
                10,
            ),
        );
        let navigator = mob_entity
            .navigator
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *navigator = crate::entity::ai::pathfinder::Navigator::water_bound(true);

        let nautilus = Self {
            mob_entity,
            ageable_data: crate::entity::ageable::AgeableData::default(),
            is_tame: AtomicBool::new(false),
            owner: AtomicCell::new(None),
            is_dashing: AtomicBool::new(false),
            dash_ticks: AtomicI32::new(0),
            dash_cooldown: AtomicI32::new(0),
            inventory: Mutex::new(vec![ItemStack::new(0, &rocketmc_data::item::Item::AIR); 9]),
            jump_was_pressed: AtomicBool::new(false),
        };
        let mob_arc = Arc::new(nautilus);

        {
            let mob_weak: std::sync::Weak<dyn Mob> = {
                let mob_dyn: Arc<dyn Mob> = mob_arc.clone();
                Arc::downgrade(&mob_dyn)
            };
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            // Basic water-animal goals: panic when hurt, follow the owner once
            // tamed, wander around and look at things.
            goal_selector.add_goal(
                0,
                crate::entity::ai::goal::escape_danger::EscapeDangerGoal::new(1.25),
            );
            goal_selector.add_goal(1, Box::new(MeleeAttackGoal::new(1.2, true)));
            goal_selector.add_goal(
                2,
                crate::entity::ai::goal::follow_owner::FollowOwnerGoal::new(1.0, 6.0, 2.0),
            );
            goal_selector.add_goal(3, crate::entity::ai::goal::breed::BreedGoal::new(1.0));
            goal_selector.add_goal(
                4,
                Box::new(crate::entity::ai::goal::tempt::TemptGoal::with_tag(
                    1.0,
                    &tag::Item::MINECRAFT_NAUTILUS_FOOD,
                    false,
                )),
            );
            goal_selector.add_goal(
                5,
                Box::new(
                    crate::entity::ai::goal::move_towards_restriction::MoveTowardsRestrictionGoal::new(
                        1.0,
                    )
                    .gated_by(Self::nautilus_is_unridden),
                ),
            );
            goal_selector.add_goal(
                6,
                Box::new(
                    crate::entity::ai::goal::random_swimming::RandomSwimmingGoal::new(1.0, 40),
                ),
            );
            goal_selector.add_goal(
                7,
                crate::entity::ai::goal::look_at_entity::LookAtEntityGoal::with_default(
                    mob_weak,
                    &EntityType::PLAYER,
                    8.0,
                ),
            );
            goal_selector.add_goal(
                8,
                Box::new(crate::entity::ai::goal::look_around::RandomLookAroundGoal::default()),
            )
        };

        {
            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(1, Box::new(RevengeGoal::new(true)));
            hunting::apply(
                target_selector,
                &mob_arc.mob_entity,
                &[Hunt::new(
                    2,
                    TargetMatch::Tag(&tag::EntityType::MINECRAFT_NAUTILUS_HOSTILES),
                    false,
                )],
            )
        };

        mob_arc
    }

    /// Opens the two-slot Nautilus inventory (saddle and Nautilus armor).
    /// Nautiluses have no chest/storage slots.
    pub fn open_custom_inventory_screen(&self, player: &Arc<Player>) {
        let entity = self.get_entity();
        if !self.is_tame()
            || entity.age.load(Ordering::Relaxed) < 0
            || (entity.has_passengers() && !entity.has_passenger(player.entity_id()))
        {
            return;
        }
        let Some(mount) = entity.world.load().get_entity_by_id(entity.entity_id) else {
            return;
        };
        let mount = Arc::downgrade(&mount);
        let empty_inventory: Arc<dyn Inventory> = Arc::new(SimpleInventory::new(0));
        let saddle_inventory: Arc<dyn Inventory> = Arc::new(EquipmentSlotContainer::new(
            mount.clone(),
            EquipmentSlot::SADDLE,
        ));
        let armor_inventory: Arc<dyn Inventory> = Arc::new(EquipmentSlotContainer::new(
            mount.clone(),
            EquipmentSlot::BODY,
        ));
        let bedrock_equip_slots = [
            Some(MountScreenHandler::SLOT_SADDLE),
            Some(MountScreenHandler::SLOT_BODY_ARMOR),
        ];

        player.open_mount_screen(
            0,
            entity.entity_id,
            bedrock_equip_slots,
            bedrock_equip_slots_nbt(&[
                ("minecraft:saddle", 0, &["minecraft:saddle"]),
                (
                    "minecraft:iron_nautilus_armor",
                    1,
                    &[
                        "minecraft:copper_nautilus_armor",
                        "minecraft:diamond_nautilus_armor",
                        "minecraft:golden_nautilus_armor",
                        "minecraft:iron_nautilus_armor",
                        "minecraft:netherite_nautilus_armor",
                    ],
                ),
            ]),
            |sync_id, player_inventory| {
                let mut handler = NautilusInventoryScreenHandler::new(
                    sync_id,
                    player_inventory,
                    empty_inventory,
                    saddle_inventory,
                    armor_inventory,
                    0,
                );
                handler.mount_handler.bedrock_equip_slots = bedrock_equip_slots;
                handler.mount_handler.validity_check = Some(Box::new(move |inventory_player| {
                    let Some(player) = inventory_player.as_any().downcast_ref::<Player>() else {
                        return false;
                    };
                    mount.upgrade().is_some_and(|mount| {
                        mount.get_entity().is_alive()
                            && mount
                                .get_mob()
                                .and_then(Mob::as_nautilus)
                                .is_some_and(|nautilus| {
                                    nautilus.is_tame()
                                        && nautilus.get_entity().age.load(Ordering::Relaxed) >= 0
                                })
                            && player.can_interact_with_entity(mount.as_ref(), 4.0)
                    })
                }));
                Arc::new(Mutex::new(handler))
            },
        );
    }

    pub fn is_dashing(&self) -> bool {
        self.is_dashing.load(Ordering::Relaxed)
    }

    pub fn set_dashing(&self, dashing: bool) {
        self.is_dashing.store(dashing, Ordering::Relaxed);
        self.mob_entity
            .living_entity
            .entity
            .set_synced_data(rocketmc_data::tracked_data::nautilus::DASH, dashing);
    }

    pub fn is_tame(&self) -> bool {
        self.is_tame.load(Ordering::Relaxed)
    }

    pub fn set_tame(&self, tame: bool, owner: Option<Uuid>) {
        self.is_tame.store(tame, Ordering::Relaxed);
        self.owner.store(owner);
    }

    pub fn get_ambient_sound(&self) -> Sound {
        let is_baby = self
            .mob_entity
            .living_entity
            .entity
            .age
            .load(Ordering::Relaxed)
            < 0;
        let is_water = self
            .mob_entity
            .living_entity
            .entity
            .touching_water
            .load(Ordering::Relaxed);
        if is_baby {
            if is_water {
                Sound::EntityBabyNautilusAmbient
            } else {
                Sound::EntityBabyNautilusAmbientLand
            }
        } else if is_water {
            Sound::EntityNautilusAmbient
        } else {
            Sound::EntityNautilusAmbientLand
        }
    }

    pub fn get_dash_sound(&self) -> Sound {
        let is_water = self
            .mob_entity
            .living_entity
            .entity
            .touching_water
            .load(Ordering::Relaxed);
        if is_water {
            Sound::EntityNautilusDash
        } else {
            Sound::EntityNautilusDashLand
        }
    }

    pub fn get_dash_ready_sound(&self) -> Sound {
        let is_water = self
            .mob_entity
            .living_entity
            .entity
            .touching_water
            .load(Ordering::Relaxed);
        if is_water {
            Sound::EntityNautilusDashReady
        } else {
            Sound::EntityNautilusDashReadyLand
        }
    }

    pub fn get_eat_sound(&self) -> Sound {
        let is_baby = self
            .mob_entity
            .living_entity
            .entity
            .age
            .load(Ordering::Relaxed)
            < 0;
        if is_baby {
            Sound::EntityBabyNautilusEat
        } else {
            Sound::EntityNautilusEat
        }
    }
}

impl Animal for NautilusEntity {
    fn play_eating_sound(&self) {
        self.make_sound(if self.mob_entity.living_entity.is_baby() {
            Sound::EntityBabyNautilusEat
        } else {
            Sound::EntityNautilusEat
        });
    }

    fn is_food(&self, item_stack: &ItemStack) -> bool {
        item_stack.item.has_tag(&tag::Item::MINECRAFT_NAUTILUS_FOOD)
    }

    fn can_mate(&self, partner: &dyn EntityBase) -> bool {
        self.is_tame()
            && partner
                .cast_any()
                .downcast_ref::<Self>()
                .is_some_and(Self::is_tame)
    }
}

impl CustomSound for NautilusEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        let is_water = entity.touching_water.load(Ordering::Relaxed);
        Some(if is_baby {
            if is_water {
                Sound::EntityBabyNautilusHurt
            } else {
                Sound::EntityBabyNautilusHurtLand
            }
        } else if is_water {
            Sound::EntityNautilusHurt
        } else {
            Sound::EntityNautilusHurtLand
        })
    }

    fn death_sound(&self) -> Option<Sound> {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        let is_water = entity.touching_water.load(Ordering::Relaxed);
        Some(if is_baby {
            if is_water {
                Sound::EntityBabyNautilusDeath
            } else {
                Sound::EntityBabyNautilusDeathLand
            }
        } else if is_water {
            Sound::EntityNautilusDeath
        } else {
            Sound::EntityNautilusDeathLand
        })
    }
}

impl crate::entity::ageable::AgeableMob for NautilusEntity {
    fn get_ageable_data(&self) -> &crate::entity::ageable::AgeableData {
        &self.ageable_data
    }
}

impl AgeableWaterCreature for NautilusEntity {}

impl Mob for NautilusEntity {
    fn base_tick(&self) {
        // Nautiluses breathe underwater but suffocate when kept out of water.
        self.handle_air_supply(self.get_entity().air_supply.load(Ordering::Relaxed), self);
    }

    fn as_ageable(&self) -> Option<&dyn crate::entity::ageable::AgeableMob> {
        Some(self)
    }

    fn can_dispenser_equip_into_slot(&self, slot: &EquipmentSlot) -> bool {
        *slot == EquipmentSlot::BODY
            || *slot == EquipmentSlot::SADDLE
            || self.mob_entity.can_pick_up_loot()
    }

    fn is_tamed(&self) -> bool {
        self.is_tame()
    }

    fn get_owner_uuid(&self) -> Option<Uuid> {
        self.owner.load()
    }

    fn mob_controlling_passenger(&self) -> Option<Arc<dyn EntityBase>> {
        self.saddled_controlling_passenger(None)
    }

    fn mob_travel_when_controlled(&self) -> bool {
        self.mob_controlling_passenger().is_some()
    }

    fn travel(&self, caller: &dyn EntityBase) -> bool {
        let entity = self.get_entity();
        if let Some(passenger) = self.mob_controlling_passenger()
            && let Some(player) = passenger.get_player()
        {
            let input = player.last_input.load(Ordering::Relaxed);
            let pitch = player.get_entity().pitch.load();
            entity.yaw.store(player.get_entity().yaw.load());
            entity.pitch.store(pitch);
            self.mob_entity
                .living_entity
                .movement_input
                .store(Self::passenger_swim_input(input, pitch));
            self.mob_entity.living_entity.set_speed(
                self.mob_entity
                    .living_entity
                    .get_attribute_value(&Attributes::MOVEMENT_SPEED) as f32,
            );

            let jump_pressed = input & SPlayerInput::JUMP != 0;
            let was_pressed = self.jump_was_pressed.swap(jump_pressed, Ordering::Relaxed);
            if jump_pressed && !was_pressed {
                self.start_rider_dash(player);
            }
        } else {
            self.jump_was_pressed.store(false, Ordering::Relaxed);
        }

        if entity.is_in_water() {
            self.travel_in_water(
                caller,
                self.get_mob_gravity(),
                entity.velocity.load().y <= 0.0,
            );
            true
        } else {
            // On land, use ordinary mob travel; Nautilus is an aquatic mount.
            false
        }
    }

    fn mob_get_swim_sound(&self) -> Option<Sound> {
        let is_baby = self
            .mob_entity
            .living_entity
            .entity
            .age
            .load(Ordering::Relaxed)
            < 0;
        Some(if is_baby {
            Sound::EntityBabyNautilusSwim
        } else {
            Sound::EntityNautilusSwim
        })
    }

    /// Vanilla `AbstractNautilus` steps silently.
    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {}

    fn as_custom_sound(&self) -> Option<&dyn crate::entity::custom_sound::CustomSound> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn as_nautilus(&self) -> Option<&NautilusEntity> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_bool("IsTame", self.is_tame.load(Ordering::Relaxed));
        nbt.put_int("DashCooldown", self.dash_cooldown.load(Ordering::Relaxed));
        if let Some(owner) = self.owner.load() {
            nbt.put_uuid("Owner", owner);
        }
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.mob_entity
            .read_legacy_saddle(nbt.get_bool("Saddled") == Some(true));
        if let Some(is_tame) = nbt.get_bool("IsTame") {
            self.is_tame.store(is_tame, Ordering::Relaxed);
        }
        if let Some(dash) = nbt.get_int("DashCooldown") {
            self.dash_cooldown.store(dash, Ordering::Relaxed);
        }
        if let Some(owner) = nbt.get_uuid("Owner") {
            self.owner.store(Some(owner));
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn mob_init_data_tracker(&self) {
        self.mob_entity.living_entity.entity.set_synced_data(
            rocketmc_data::tracked_data::nautilus::DASH,
            self.is_dashing(),
        );
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let entity = &self.mob_entity.living_entity.entity;

        if self.is_tame() {
            let radius = if self.is_saddled() { 16 } else { 32 };
            if !self.mob_entity.has_position_target() {
                self.mob_entity.set_home_to(entity.block_pos.load(), radius);
            } else if self
                .mob_entity
                .position_target_range
                .load(Ordering::Relaxed)
                != radius
            {
                self.mob_entity
                    .set_home_to(self.mob_entity.position_target.load(), radius);
            }
        }

        if let Ok(passengers) = entity.passengers.try_lock()
            && let Some(passenger) = passengers.first()
            && let Some(player) = passenger.cast_any().downcast_ref::<Player>()
        {
            let world = entity.world.load();
            let game_time = world.get_world_age();
            if game_time % 40 == 0 {
                let player_arc = world.get_player_by_uuid(player.gameprofile.id);
                if let Some(p) = player_arc {
                    p.add_effect(Effect {
                        effect_type: &StatusEffect::BREATH_OF_THE_NAUTILUS,
                        duration: 60,
                        amplifier: 0,
                        ambient: true,
                        show_particles: true,
                        show_icon: true,
                        blend: true,
                    });
                }
            }
        }

        let dash_ticks = self.dash_ticks.load(Ordering::Relaxed);
        if dash_ticks > 0 {
            let remaining = dash_ticks - 1;
            self.dash_ticks.store(remaining, Ordering::Relaxed);
            if remaining == 0 {
                self.set_dashing(false);
            }
        }

        // A wild Nautilus dashes toward a nearby target when provoked. Its target
        // selector also gives it the vanilla preference for Pufferfish.
        let cooldown = self.dash_cooldown.load(Ordering::Relaxed);
        if entity.is_in_water()
            && cooldown == 0
            && let Some(target) = self.mob_entity.get_target()
            && target.get_entity().is_alive()
        {
            let delta = target.get_entity().pos.load() - entity.pos.load();
            let distance_squared = delta.length_squared();
            if (9.0..=100.0).contains(&distance_squared) {
                entity.set_velocity(delta.normalize() * 1.15 + Vector3::new(0.0, 0.08, 0.0));
                self.set_dashing(true);
                self.dash_ticks.store(10, Ordering::Relaxed);
                self.dash_cooldown.store(40, Ordering::Relaxed);
                entity.world.load().play_sound(
                    self.get_dash_sound(),
                    SoundCategory::Neutral,
                    &entity.pos.load(),
                );
            }
        }

        let cooldown = self.dash_cooldown.load(Ordering::Relaxed);
        if cooldown > 0 {
            let next = cooldown - 1;
            self.dash_cooldown.store(next, Ordering::Relaxed);
            if next == 0 {
                let world = entity.world.load();
                world.play_sound(
                    self.get_dash_ready_sound(),
                    SoundCategory::Neutral,
                    &entity.pos.load(),
                );
            }
        }

        if entity.touching_water.load(Ordering::Relaxed) {
            let velo = entity.velocity.load();
            let speed = velo.length();
            let prob = (speed * 2.0).clamp(0.15, 1.0);
            if rand::random::<f64>() < prob {
                let world = entity.world.load();
                let pos = entity.pos.load();
                world.spawn_particle(
                    pos + Vector3::new(0.0, 0.25, 0.0),
                    Vector3::new(0.4, 0.4, 0.4),
                    0.5,
                    2,
                    Particle::Bubble,
                );
            }
        }
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        let mob_entity = &self.mob_entity;
        let entity = &mob_entity.living_entity.entity;
        // Vanilla Nautiluses become persistent as soon as a player interacts,
        // even when the held item does not trigger a special interaction.
        mob_entity.set_persistence_required();

        // Sneak-use opens the same inventory screen as the mounted inventory key.
        if self.is_tame()
            && entity.age.load(Ordering::Relaxed) >= 0
            && player.get_entity().is_sneaking()
        {
            self.open_custom_inventory_screen(player);
            return true;
        }

        // Only pufferfish and pufferfish buckets tame Nautiluses. The broader
        // food tag is for feeding, breeding, baby growth, and temptation.
        if !self.is_tame()
            && item_stack
                .item
                .has_tag(&tag::Item::MINECRAFT_NAUTILUS_TAMING_ITEMS)
        {
            Self::consume_food_item(player, item_stack);
            if rand::random_range(0..3) == 0 && self.approve_taming(player) {
                self.set_tame(true, Some(player.gameprofile.id));
                mob_entity.set_home_to(entity.block_pos.load(), 32);
                mob_entity
                    .navigator
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .stop();
                let world = entity.world.load();
                world.send_entity_status(
                    entity,
                    EntityStatus::TamingSucceeded,
                    ActorEventID::TamingSucceeded,
                );
            } else {
                let world = entity.world.load();
                world.send_entity_status(
                    entity,
                    EntityStatus::TamingFailed,
                    ActorEventID::TamingFailed,
                );
            }
            entity.world.load().play_sound(
                self.get_eat_sound(),
                SoundCategory::Neutral,
                &entity.pos.load(),
            );
            mob_entity.set_persistence_required();
            return true;
        }

        if self.is_food(item_stack) && (self.is_tame() || self.get_age() < 0) {
            let living = &mob_entity.living_entity;
            let health = living.health.load();
            if self.is_tame() && health < living.get_max_health() {
                let healing = Self::healing_from_food(item_stack.item);
                Self::consume_food_item(player, item_stack);
                living.heal(healing);
                self.play_eating_sound();
                mob_entity.set_persistence_required();
                return true;
            }

            if self.is_tame()
                && self.get_age() >= 0
                && mob_entity.is_breeding_ready()
                && !mob_entity.is_in_love()
            {
                Self::consume_food_item(player, item_stack);
                if self.set_in_love(player) {
                    self.play_eating_sound();
                }
                mob_entity.set_persistence_required();
                return true;
            }

            if self.can_age_up() {
                let age = self.get_age();
                Self::consume_food_item(player, item_stack);
                self.age_up(
                    crate::entity::ageable::get_speed_up_seconds_when_feeding(-age),
                    true,
                );
                entity.world.load().spawn_particle(
                    entity.pos.load() + Vector3::new(0.0, f64::from(entity.height()), 0.0),
                    Vector3::new(0.5, 0.5, 0.5),
                    1.0,
                    7,
                    Particle::HappyVillager,
                );
                self.play_eating_sound();
                mob_entity.set_persistence_required();
                return true;
            }
        }

        if self.is_tame() && !player.get_entity().is_sneaking() {
            if equip_on_target(self, player, item_stack) {
                mob_entity.set_persistence_required();
                return true;
            }

            // An empty hand mounts the Nautilus; fish remain available for feeding.
            if item_stack.is_empty() {
                let world = player.world();
                if let Some(vehicle) = world.get_entity_by_id(entity.entity_id)
                    && let Some(passenger) = world.get_player_by_id(player.entity_id())
                {
                    entity.add_passenger(vehicle, passenger as Arc<dyn EntityBase>);
                    mob_entity.set_persistence_required();
                    return true;
                }
            }
        }

        let interacted = mob_entity.mob_interact(player, item_stack, self.can_be_leashed());
        if interacted {
            mob_entity.set_persistence_required();
        }
        interacted
    }

    fn can_use_slot(&self, slot: &EquipmentSlot) -> bool {
        (*slot != EquipmentSlot::SADDLE && *slot != EquipmentSlot::BODY)
            || (self.mob_entity.living_entity.entity.is_alive()
                && self.get_entity().age.load(Ordering::Relaxed) >= 0
                && self.is_tame())
    }

    fn get_equip_sound(&self, slot: &EquipmentSlot) -> Option<Sound> {
        if *slot != EquipmentSlot::SADDLE {
            return None;
        }
        Some(if self.get_entity().is_under_water() {
            Sound::ItemNautilusSaddleUnderwaterEquip
        } else {
            Sound::ItemNautilusSaddleEquip
        })
    }
}

#[cfg(test)]
mod tests {
    use super::NautilusEntity;
    use rocketmc_protocol::java::server::play::SPlayerInput;

    #[test]
    fn rider_swim_input_maps_directional_and_vertical_controls() {
        let forward = NautilusEntity::passenger_swim_input(SPlayerInput::FORWARD, 0.0);
        assert!((forward.z - 1.0).abs() < f64::EPSILON);
        assert!(forward.x.abs() < f64::EPSILON);
        assert!(forward.y.abs() < f64::EPSILON);

        let backward = NautilusEntity::passenger_swim_input(SPlayerInput::BACKWARD, 0.0);
        assert!((backward.z + 1.0).abs() < f64::EPSILON);
        let right = NautilusEntity::passenger_swim_input(SPlayerInput::RIGHT, 0.0);
        assert_eq!(right.x, 1.0);
        let left = NautilusEntity::passenger_swim_input(SPlayerInput::LEFT, 0.0);
        assert_eq!(left.x, -1.0);
        let jump = NautilusEntity::passenger_swim_input(SPlayerInput::JUMP, 0.0);
        assert_eq!(jump.y, 0.0);
        let down = NautilusEntity::passenger_swim_input(SPlayerInput::SNEAK, 0.0);
        assert_eq!(down.y, -1.0);
    }

    #[test]
    fn rider_pitch_aims_swimming_forward_input_up_or_down() {
        let looking_up = NautilusEntity::passenger_swim_input(SPlayerInput::FORWARD, -45.0);
        let looking_down = NautilusEntity::passenger_swim_input(SPlayerInput::FORWARD, 45.0);
        assert!(looking_up.y > 0.0);
        assert!(looking_down.y < 0.0);
    }
}
