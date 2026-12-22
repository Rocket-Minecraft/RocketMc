use crossbeam::atomic::AtomicCell;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, Weak};
use uuid::Uuid;

use rand::RngExt;
use rocketmc_data::BlockState;
use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::entity::{EntityStatus, EntityType};
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::bedrock::server::ActorEventID;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::custom_sound::CustomSound;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        escape_danger::EscapeDangerGoal, follow_owner::FollowOwnerGoal,
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        melee_attack::MeleeAttackGoal, random_swimming::RandomSwimmingGoal, revenge::RevengeGoal,
        swim::SwimGoal, tempt::TemptGoal, wander_around::WanderAroundGoal,
    },
    mob::{Mob, MobEntity},
};

use crate::entity::mob::equipment::{EquipmentSlotContainer, equip_on_target};
use crate::entity::passive::abstract_horse::bedrock_equip_slots_nbt;
use crate::entity::passive::animal::Animal;
use crate::entity::player::Player;
use rocketmc_inventory::Inventory;
use rocketmc_inventory::inventory::SimpleInventory;
use rocketmc_inventory::mount_screen_handler::{
    MountScreenHandler, NautilusInventoryScreenHandler,
};

/// Zombie Nautiluses are neutral when unmounted. A hostile Drowned can spawn
/// as a trident-bearing jockey; tame players can saddle and ride the mount.
pub struct ZombieNautilusEntity {
    pub mob_entity: MobEntity,
    pub is_tame: AtomicBool,
    pub owner: AtomicCell<Option<Uuid>>,
    pub inventory: Mutex<Vec<ItemStack>>,
    is_dashing: AtomicBool,
    dash_ticks: AtomicI32,
    dash_cooldown: AtomicI32,
}

impl ZombieNautilusEntity {
    fn consume_food_item(player: &Player, item_stack: &mut ItemStack) {
        let item = item_stack.item;
        let is_fish_bucket = item.id == Item::PUFFERFISH_BUCKET.id
            || item.id == Item::COD_BUCKET.id
            || item.id == Item::SALMON_BUCKET.id
            || item.id == Item::TROPICAL_FISH_BUCKET.id;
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
            // Pufferfish, tropical fish, and their buckets restore one heart.
            2.0
        }
    }

    pub fn new(entity: Entity) -> Arc<Self> {
        let mut mob_entity = MobEntity::new(entity);
        // Smooth-swimming movement + water navigation, like the nautilus.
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

        let zombie_nautilus = Self {
            mob_entity,
            is_tame: AtomicBool::new(false),
            owner: AtomicCell::new(None),
            inventory: Mutex::new(vec![ItemStack::new(0, &Item::AIR); 9]),
            is_dashing: AtomicBool::new(false),
            dash_ticks: AtomicI32::new(0),
            dash_cooldown: AtomicI32::new(0),
        };
        let mob_arc = Arc::new(zombie_nautilus);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;
            let target_selector = &mob_arc.mob_entity.target_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(1, EscapeDangerGoal::new(1.25));
            goal_selector.add_goal(3, FollowOwnerGoal::new(1.0, 6.0, 2.0));
            // Vanilla fish and fish buckets attract an unmounted Zombie Nautilus.
            goal_selector.add_goal(
                4,
                Box::new(TemptGoal::with_tag(
                    1.0,
                    &tag::Item::MINECRAFT_NAUTILUS_FOOD,
                    false,
                )),
            );
            goal_selector.add_goal(5, Box::new(RandomSwimmingGoal::new(1.0, 40)));
            goal_selector.add_goal(6, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                7,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(8, Box::new(RandomLookAroundGoal::default()));
            // Neutral until attacked: retaliation is the only source of targets.
            target_selector.add_goal(1, Box::new(RevengeGoal::new(false)));
            goal_selector.add_goal(2, Box::new(MeleeAttackGoal::new(1.2, true)));
        };

        mob_arc
    }

    /// Opens the two-slot Zombie Nautilus inventory (saddle and Nautilus armor).
    /// The mount has no general storage slots.
    pub fn open_custom_inventory_screen(&self, player: &Arc<Player>) {
        let entity = self.get_entity();
        if !self.is_tamed()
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
                                .and_then(|mob| mob.as_zombie_nautilus())
                                .is_some_and(super::super::mob::Mob::is_tamed)
                            && player.can_interact_with_entity(mount.as_ref(), 4.0)
                    })
                }));
                Arc::new(Mutex::new(handler))
            },
        );
    }
}

impl Animal for ZombieNautilusEntity {
    fn is_food(&self, item_stack: &ItemStack) -> bool {
        item_stack.item.has_tag(&tag::Item::MINECRAFT_NAUTILUS_FOOD)
    }

    fn play_eating_sound(&self) {
        self.make_sound(Sound::EntityZombieNautilusEat);
    }
}

impl CustomSound for ZombieNautilusEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        Some(
            if self.get_entity().touching_water.load(Ordering::Relaxed) {
                Sound::EntityZombieNautilusHurt
            } else {
                Sound::EntityZombieNautilusHurtLand
            },
        )
    }

    fn death_sound(&self) -> Option<Sound> {
        Some(
            if self.get_entity().touching_water.load(Ordering::Relaxed) {
                Sound::EntityZombieNautilusDeath
            } else {
                Sound::EntityZombieNautilusDeathLand
            },
        )
    }
}

impl Mob for ZombieNautilusEntity {
    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn is_tamed(&self) -> bool {
        self.is_tame.load(Ordering::Relaxed)
    }

    fn as_zombie_nautilus(&self) -> Option<&ZombieNautilusEntity> {
        Some(self)
    }

    fn can_be_leashed(&self) -> bool {
        self.mob_entity.get_target().is_none() && !self.get_entity().has_passengers()
    }

    fn get_owner_uuid(&self) -> Option<Uuid> {
        self.owner.load()
    }

    fn mob_controlling_passenger(&self) -> Option<Arc<dyn EntityBase>> {
        self.saddled_controlling_passenger(None)
    }

    fn can_dispenser_equip_into_slot(&self, slot: &EquipmentSlot) -> bool {
        *slot == EquipmentSlot::BODY || *slot == EquipmentSlot::SADDLE
    }

    fn can_use_slot(&self, slot: &EquipmentSlot) -> bool {
        (*slot != EquipmentSlot::SADDLE && *slot != EquipmentSlot::BODY)
            || (self.get_entity().is_alive() && self.is_tamed())
    }

    fn get_equip_sound(&self, slot: &EquipmentSlot) -> Option<Sound> {
        (*slot == EquipmentSlot::SADDLE).then_some(Sound::ItemNautilusSaddleEquip)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_bool("IsTame", self.is_tame.load(Ordering::Relaxed));
        if let Some(owner) = self.owner.load() {
            nbt.put_uuid("Owner", owner);
        }
        let saddle = self.is_saddled();
        nbt.put_bool("Saddled", saddle);
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(tame) = nbt.get_bool("IsTame") {
            self.is_tame.store(tame, Ordering::Relaxed);
        }
        self.owner.store(nbt.get_uuid("Owner"));
        self.mob_entity
            .read_legacy_saddle(nbt.get_bool("Saddled") == Some(true));
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        if self.is_tamed() && player.get_entity().is_sneaking() {
            self.open_custom_inventory_screen(player);
            return true;
        }

        if !self.is_tamed()
            && item_stack
                .item
                .has_tag(&tag::Item::MINECRAFT_NAUTILUS_TAMING_ITEMS)
        {
            Self::consume_food_item(player, item_stack);
            let entity = self.get_entity();
            let world = entity.world.load();
            if self.get_random().random_range(0..3) == 0 && self.approve_taming(player) {
                self.is_tame.store(true, Ordering::Relaxed);
                self.owner.store(Some(player.gameprofile.id));
                self.mob_entity.steered().navigator().stop();
                world.send_entity_status(
                    entity,
                    EntityStatus::TamingSucceeded,
                    ActorEventID::TamingSucceeded,
                );
            } else {
                world.send_entity_status(
                    entity,
                    EntityStatus::TamingFailed,
                    ActorEventID::TamingFailed,
                );
            }
            world.play_sound(
                Sound::EntityZombieNautilusEat,
                SoundCategory::Neutral,
                &entity.pos.load(),
            );
            return true;
        }

        if self.is_tamed() && self.is_food(item_stack) {
            let living = &self.mob_entity.living_entity;
            if living.health.load() < living.get_max_health() {
                let healing = Self::healing_from_food(item_stack.item);
                Self::consume_food_item(player, item_stack);
                living.heal(healing);
                self.play_eating_sound();
                return true;
            }
        }

        if self.is_tamed() && !player.get_entity().is_sneaking() {
            if equip_on_target(self, player, item_stack) {
                return true;
            }
            let entity = self.get_entity();
            if let Some(vehicle) = player.world().get_entity_by_id(entity.entity_id)
                && let Some(passenger) = player.world().get_player_by_id(player.entity_id())
            {
                entity.add_passenger(vehicle, passenger as Arc<dyn EntityBase>);
                return true;
            }
        }

        // Do not route fish feeding through Animal::animal_interact: Zombie
        // Nautiluses cannot breed, so fish heals them rather than setting love.
        self.mob_entity
            .mob_interact(player, item_stack, self.can_be_leashed())
    }

    fn mob_get_swim_sound(&self) -> Option<Sound> {
        Some(Sound::EntityZombieNautilusSwim)
    }

    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(
            if self.get_entity().touching_water.load(Ordering::Relaxed) {
                Sound::EntityZombieNautilusAmbient
            } else {
                Sound::EntityZombieNautilusAmbientLand
            },
        )
    }

    fn mob_init_data_tracker(&self) {
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::zombie_nautilus::DASH,
            self.is_dashing.load(Ordering::Relaxed),
        );
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let entity = &self.mob_entity.living_entity.entity;
        let yaw = entity.yaw.load();
        entity.body_yaw.store(yaw);
        entity.head_yaw.store(yaw);

        let cooldown = self.dash_cooldown.load(Ordering::Relaxed);
        if cooldown > 0 {
            self.dash_cooldown.store(cooldown - 1, Ordering::Relaxed);
        }
        let dash_ticks = self.dash_ticks.load(Ordering::Relaxed);
        if dash_ticks > 0 {
            let remaining = dash_ticks - 1;
            self.dash_ticks.store(remaining, Ordering::Relaxed);
            if remaining == 0 {
                self.is_dashing.store(false, Ordering::Relaxed);
                entity.set_synced_data(rocketmc_data::tracked_data::zombie_nautilus::DASH, false);
            }
        }

        // A provoked Zombie Nautilus lunges at a nearby attacker while swimming.
        if !entity.touching_water.load(Ordering::Relaxed)
            || self.dash_cooldown.load(Ordering::Relaxed) > 0
        {
            return;
        }
        let Some(target) = self.mob_entity.get_target() else {
            return;
        };
        if !target.get_entity().is_alive() {
            return;
        }
        let delta = target.get_entity().pos.load() - entity.pos.load();
        let distance_squared = delta.length_squared();
        if !(9.0..=100.0).contains(&distance_squared) {
            return;
        }

        entity.set_velocity(delta.normalize() * 1.15 + Vector3::new(0.0, 0.08, 0.0));
        self.is_dashing.store(true, Ordering::Relaxed);
        self.dash_ticks.store(10, Ordering::Relaxed);
        self.dash_cooldown.store(40, Ordering::Relaxed);
        entity.set_synced_data(rocketmc_data::tracked_data::zombie_nautilus::DASH, true);
        entity.world.load().play_sound(
            Sound::EntityZombieNautilusDash,
            SoundCategory::Neutral,
            &entity.pos.load(),
        );
    }

    /// An aquatic mob: it breathes underwater and never drowns.
    fn can_breathe_underwater(&self) -> bool {
        true
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        // Swimming mob: no step sounds (vanilla plays swim splashes).
    }
}
