use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crossbeam::atomic::AtomicCell;

use crate::entity::player::Player;
use crate::entity::{Entity, EntityBase, living::LivingEntity};
use crate::server::Server;

use rocketmc_data::damage::DamageType;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::java::client::play::Metadata;

use rocketmc_util::math::vector3::Vector3;

use super::container::{self, ChestVehicleInventory};
use crate::entity::vehicle::vehicle::VehicleEntity;

const FRONT_SEAT_OFFSET: f32 = 0.2;
const BACK_SEAT_OFFSET: f32 = -0.6;
const ANIMAL_SEAT_SHIFT: f32 = 0.2;
const MAX_PASSENGERS: usize = 2;
const CHEST_BOAT_CONTAINER_SIZE: usize = 27;

pub struct BoatEntity {
    pub vehicle: VehicleEntity,
    ticks_underwater: AtomicCell<f32>,
    left_paddle_moving: AtomicBool,
    right_paddle_moving: AtomicBool,
    /// Chest boats and chest rafts (vanilla `AbstractChestBoat`): the
    /// 27-slot container.
    chest: Option<Arc<ChestVehicleInventory>>,
}

impl BoatEntity {
    pub const fn new(mut entity: Entity) -> Self {
        entity.blocks_building = true;
        Self {
            vehicle: VehicleEntity::new(entity),
            ticks_underwater: AtomicCell::new(0.0),
            left_paddle_moving: AtomicBool::new(false),
            right_paddle_moving: AtomicBool::new(false),
            chest: None,
        }
    }

    /// Creates the right boat for `entity`'s type: chest boats and chest
    /// rafts get their container, everything else is a plain boat.
    pub fn for_type(entity: Entity) -> Self {
        let name = entity.entity_type.resource_name;
        if name.ends_with("_chest_boat") || name.ends_with("_chest_raft") {
            Self::with_chest(entity)
        } else {
            Self::new(entity)
        }
    }

    /// Vanilla `AbstractChestBoat`: a boat with a 27-slot chest.
    pub fn with_chest(mut entity: Entity) -> Self {
        entity.blocks_building = true;
        Self {
            vehicle: VehicleEntity::new(entity),
            ticks_underwater: AtomicCell::new(0.0),
            left_paddle_moving: AtomicBool::new(false),
            right_paddle_moving: AtomicBool::new(false),
            chest: Some(Arc::new(ChestVehicleInventory::new(
                CHEST_BOAT_CONTAINER_SIZE,
            ))),
        }
    }

    /// Vanilla `AbstractChestBoat.getMaxPassengers`: chest boats seat one.
    const fn max_passengers(&self) -> usize {
        if self.chest.is_some() {
            1
        } else {
            MAX_PASSENGERS
        }
    }

    pub fn set_paddles(&self, left: bool, right: bool) {
        self.left_paddle_moving.store(left, Ordering::Relaxed);
        self.right_paddle_moving.store(right, Ordering::Relaxed);

        self.vehicle.entity.send_meta_data(
            &[
                Metadata::new(rocketmc_data::tracked_data::boat::ID_PADDLE_LEFT, left),
                Metadata::new(rocketmc_data::tracked_data::boat::ID_PADDLE_RIGHT, right),
            ],
            None,
        );
    }

    fn send_wobble_metadata(&self) {
        self.vehicle.send_wobble_metadata();
    }

    /// Vanilla `AbstractBoat.tick` entity pickup: while no player is steering, any
    /// living, pushable entity that touches the boat, is narrower than it, is not
    /// tagged `cannot_be_pushed_onto_boats` and is not already riding starts riding
    /// it, up to the seat limit. This is how cows, sheep, villagers, zombies etc.
    /// end up sitting in boats like in vanilla.
    fn pick_up_nearby_entities(&self) {
        let boat = &self.vehicle.entity;
        let world = boat.world.load();

        let controlled_by_player = self
            .get_controlling_passenger()
            .is_some_and(|passenger| passenger.get_player().is_some());
        if controlled_by_player || self.ticks_underwater.load() >= 60.0 {
            return;
        }

        let seats_used = || {
            boat.passengers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len()
        };
        if seats_used() >= self.max_passengers() {
            return;
        }

        // Vanilla `getBoundingBox().inflate(0.2, -0.01, 0.2)`.
        let pickup_box = boat.bounding_box.load().expand(0.2, -0.01, 0.2);
        let boat_bb = boat.bounding_box.load();
        let boat_width = boat_bb.max.x - boat_bb.min.x;

        for other in world.get_entities_at_box(&pickup_box) {
            if seats_used() >= self.max_passengers() {
                break;
            }
            let other_entity = other.get_entity();
            if other_entity.entity_id == boat.entity_id
                || !other_entity.is_alive()
                || other.get_living_entity().is_none()
                || other.is_spectator()
                || !other.is_pushable()
                || other.is_passenger()
                || other.has_passenger(self)
                || other_entity.riding_cooldown.load(Ordering::Relaxed) > 0
                || other_entity.is_sneaking()
                || other_entity
                    .entity_type
                    .has_tag(&tag::EntityType::MINECRAFT_CANNOT_BE_PUSHED_ONTO_BOATS)
            {
                continue;
            }

            // Vanilla `hasEnoughSpaceFor`: the entity must be narrower than the boat.
            let other_bb = other_entity.bounding_box.load();
            if other_bb.max.x - other_bb.min.x >= boat_width {
                continue;
            }

            let Some(vehicle) = world.get_entity_by_id(boat.entity_id) else {
                return;
            };
            boat.add_passenger(vehicle, other);
        }
    }
}

impl EntityBase for BoatEntity {
    fn passenger_attachment_point(
        &self,
        passenger: &dyn EntityBase,
        index: usize,
    ) -> Option<Vector3<f64>> {
        let entity = self.get_entity();
        let seats = entity.entity_type.boat?;
        let mut offset = seats.single_passenger_x_offset;
        let passenger_count = entity
            .passengers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len();
        if passenger_count > 1 {
            offset = if index == 0 {
                FRONT_SEAT_OFFSET
            } else {
                BACK_SEAT_OFFSET
            };
            if passenger
                .get_mob()
                .and_then(|mob| mob.as_animal())
                .is_some()
            {
                offset += ANIMAL_SEAT_SHIFT;
            }
        }
        Some(crate::entity::attachment_point(
            [0.0, seats.ride_height, f64::from(offset)],
            1.0,
            entity.yaw.load(),
        ))
    }

    fn get_controlling_passenger(&self) -> Option<Arc<dyn EntityBase>> {
        self.get_entity()
            .passengers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .first()
            .filter(|passenger| passenger.get_living_entity().is_some())
            .cloned()
    }

    fn get_entity(&self) -> &Entity {
        &self.vehicle.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        None
    }

    fn tick(&self, _caller: &dyn EntityBase, _server: &Server) {
        self.vehicle.tick();
        self.pick_up_nearby_entities();

        let underwater = self.ticks_underwater.load();
        if self.vehicle.entity.touching_water.load(Ordering::Relaxed) {
            self.ticks_underwater.store((underwater + 1.0).min(60.0));
        } else if underwater > 0.0 {
            self.ticks_underwater.store((underwater - 1.0).max(0.0));
        }
    }

    fn init_data_tracker(&self) {
        self.send_wobble_metadata();
    }

    fn can_hit(&self) -> bool {
        self.vehicle.entity.is_alive()
    }

    fn is_collidable(&self, _entity: Option<Box<dyn EntityBase>>) -> bool {
        true
    }

    fn damage_with_context(
        &self,
        _caller: &dyn EntityBase,
        amount: f32,
        _damage_type: DamageType,
        _position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        _cause: Option<&dyn EntityBase>,
    ) -> bool {
        let damaged = self.vehicle.damage_with_context(amount, source);
        // Vanilla `AbstractChestBoat.remove`: a destroyed chest boat scatters
        // its contents.
        if damaged
            && self.vehicle.entity.is_removed()
            && let Some(chest) = &self.chest
            && chest.claim_drops()
            && self
                .vehicle
                .entity
                .world
                .load()
                .level_info
                .load()
                .game_rules
                .entity_drops
        {
            let world = self.vehicle.entity.world.load();
            let position = self.vehicle.entity.block_pos.load();
            chest.unpack_loot(&crate::world::loot::LootContextParameters {
                world: Some(&world),
                position: Some(self.vehicle.entity.pos.load()),
                ..Default::default()
            });
            let inventory: std::sync::Arc<dyn rocketmc_inventory::Inventory> = chest.clone();
            world.scatter_inventory(&position, &inventory);
        }
        damaged
    }

    fn write_custom_nbt(&self, nbt: &mut NbtCompound) {
        if let Some(chest) = &self.chest {
            chest.write_nbt(nbt);
        }
    }

    fn read_custom_nbt(&self, nbt: &NbtCompound) {
        if let Some(chest) = &self.chest {
            chest.read_nbt(nbt);
        }
    }

    fn interact(&self, player: &Arc<Player>, _item_stack: &mut ItemStack) -> bool {
        let sneaking = player.get_entity().is_sneaking();
        let can_add_passenger = self
            .vehicle
            .entity
            .passengers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
            < self.max_passengers();

        // Vanilla `AbstractBoat.interact`: board when not sneaking and the
        // boat is not out of control.
        if !sneaking
            && self.ticks_underwater.load() < 60.0
            && can_add_passenger
            && !player.get_entity().has_vehicle()
        {
            let world = self.vehicle.entity.world.load();
            let Some(vehicle) = world.get_entity_by_id(self.vehicle.entity.entity_id) else {
                return false;
            };

            let Some(passenger) = world.get_player_by_id(player.entity_id()) else {
                return false;
            };

            self.vehicle
                .entity
                .add_passenger(vehicle, passenger as Arc<dyn EntityBase>);

            return true;
        }

        // Vanilla `AbstractChestBoat.interact`: when the ride did not consume
        // the interaction, a player who could still board (not sneaking) gets
        // nothing; sneaking players and a full boat open the chest instead.
        if let Some(chest) = &self.chest {
            if can_add_passenger && !sneaking {
                return false;
            }
            let resource_name = self.vehicle.entity.entity_type.resource_name;
            return container::open(
                &self.vehicle.entity,
                player,
                chest,
                rocketmc_util::text::TextComponent::translate_cross(
                    format!("entity.minecraft.{resource_name}"),
                    rocketmc_data::translation::bedrock::ENTITY_CHEST_BOAT_NAME,
                    [],
                ),
                false,
            );
        }

        false
    }

    fn set_paddle_state(&self, left: bool, right: bool) {
        self.set_paddles(left, right);
    }
    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }

    fn is_pushable(&self) -> bool {
        true
    }
}
