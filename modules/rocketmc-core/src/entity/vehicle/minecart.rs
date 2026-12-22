mod chest;
mod command_block;
mod furnace;
mod hopper;
mod rideable;
mod tnt;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rand::RngExt;
use rocketmc_protocol::java::server::play::SPlayerInput;

use crate::{
    entity::{Entity, EntityBase, living::LivingEntity, player::Player},
    server::Server,
};
use rocketmc_data::Block;
use rocketmc_data::block_properties::PoweredRailLikeProperties;
use rocketmc_data::damage::DamageType;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_inventory::Inventory;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::GameMode;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

use super::container;
use super::container::ChestVehicleInventory;
use crate::entity::vehicle::vehicle::VehicleEntity;
use chest::ChestMinecart;
use command_block::CommandBlockMinecart;
use furnace::FurnaceMinecart;
use hopper::HopperMinecart;
use rideable::RideableMinecart;
use tnt::TntMinecart;

// Vanilla `AbstractMinecart.EXITS` (26.3): the two half-block exit vectors of
// each rail shape. Ascending shapes encode the **low** end with `y = -1` and
// the high end with `y = 0` (`xNegBelow`/`xPos` etc.), which the `getPos`
// math below relies on: `y0/y1 = railY + 0.0625 + exit.y` then `y_d` doubling
// and the `+1`/`+0.5` end adjustments. Encoding the high end as `+1` instead
// double-counted the slope and rode carts a full half-block too high.
const fn get_exits(
    shape: rocketmc_data::block_properties::RailShape,
) -> (Vector3<f64>, Vector3<f64>) {
    use rocketmc_data::block_properties::RailShape;
    match shape {
        RailShape::NorthSouth => (Vector3::new(0.0, 0.0, -1.0), Vector3::new(0.0, 0.0, 1.0)),
        RailShape::EastWest => (Vector3::new(-1.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
        RailShape::AscendingEast => (Vector3::new(-1.0, -1.0, 0.0), Vector3::new(1.0, 0.0, 0.0)),
        RailShape::AscendingWest => (Vector3::new(-1.0, 0.0, 0.0), Vector3::new(1.0, -1.0, 0.0)),
        RailShape::AscendingNorth => (Vector3::new(0.0, 0.0, -1.0), Vector3::new(0.0, -1.0, 1.0)),
        RailShape::AscendingSouth => (Vector3::new(0.0, -1.0, -1.0), Vector3::new(0.0, 0.0, 1.0)),
        RailShape::SouthEast => (Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)),
        RailShape::SouthWest => (Vector3::new(0.0, 0.0, 1.0), Vector3::new(-1.0, 0.0, 0.0)),
        RailShape::NorthWest => (Vector3::new(0.0, 0.0, -1.0), Vector3::new(-1.0, 0.0, 0.0)),
        RailShape::NorthEast => (Vector3::new(0.0, 0.0, -1.0), Vector3::new(1.0, 0.0, 0.0)),
    }
}

/// Mirrors vanilla `OldMinecartBehavior.moveAlongTrack`: follow the tangent
/// between the two rail exits, preserving horizontal speed up to the vanilla cap.
fn move_along_track(
    mut velocity: Vector3<f64>,
    exit0: Vector3<f64>,
    exit1: Vector3<f64>,
) -> Vector3<f64> {
    let mut x_direction = exit1.x - exit0.x;
    let mut z_direction = exit1.z - exit0.z;
    let length = x_direction.hypot(z_direction);

    if length <= f64::EPSILON {
        return velocity;
    }

    if velocity.x * x_direction + velocity.z * z_direction < 0.0 {
        x_direction = -x_direction;
        z_direction = -z_direction;
    }

    let speed = velocity.x.hypot(velocity.z).min(2.0);
    velocity.x = speed * x_direction / length;
    velocity.z = speed * z_direction / length;
    velocity
}

#[derive(Clone, Copy, Debug)]
struct InitialRailAlignment {
    position: Vector3<f64>,
    yaw: f32,
    pitch: f32,
    flipped: bool,
}

/// Pure port of 26.3 `NewMinecartBehavior.adjustToRails(..., true)`.
fn calculate_initial_rail_alignment(
    previous_position: Vector3<f64>,
    movement: Vector3<f64>,
    rail_pos: BlockPos,
    shape: rocketmc_data::block_properties::RailShape,
    current_yaw: f32,
    mut flipped: bool,
) -> InitialRailAlignment {
    let (exit0, exit1) = get_exits(shape);
    let exit0 = exit0.multiply(0.5, 0.5, 0.5);
    let exit1 = exit1.multiply(0.5, 0.5, 0.5);

    let horizontal = |mut direction: Vector3<f64>| {
        direction.y = 0.0;
        direction
    };
    let mut horizontal_out = horizontal(exit0);
    let mut horizontal_in = horizontal(exit1);

    if (movement.length() > 1.0e-5 && movement.dot(&horizontal_out) < movement.dot(&horizontal_in))
        || is_descending(horizontal_in, shape)
    {
        std::mem::swap(&mut horizontal_out, &mut horizontal_in);
    }

    let block_bottom_center = Vector3::new(
        f64::from(rail_pos.0.x) + 0.5,
        f64::from(rail_pos.0.y),
        f64::from(rail_pos.0.z) + 0.5,
    );
    let mut yaw = 180.0 - horizontal_out.z.atan2(horizontal_out.x).to_degrees();
    yaw += if flipped { 180.0 } else { 0.0 };

    let in_corner = exit0.x != exit1.x && exit0.z != exit1.z;
    let mut target_position = if in_corner {
        let from0_to1 = exit1 - exit0;
        let from0_to_position = previous_position - block_bottom_center - exit0;
        let denominator = from0_to1.dot(&from0_to1);
        let travel_from0 = if denominator > f64::EPSILON {
            from0_to1 * (from0_to1.dot(&from0_to_position) / denominator)
        } else {
            Vector3::new(0.0, 0.0, 0.0)
        };
        yaw = 180.0 - travel_from0.z.atan2(travel_from0.x).to_degrees();
        yaw += if flipped { 180.0 } else { 0.0 };
        block_bottom_center + exit0 + travel_from0
    } else {
        let z_snap = exit0.x != exit1.x;
        let x_snap = exit0.z != exit1.z;
        Vector3::new(
            if x_snap {
                block_bottom_center.x
            } else {
                previous_position.x
            },
            block_bottom_center.y,
            if z_snap {
                block_bottom_center.z
            } else {
                previous_position.z
            },
        )
    };

    let mut pitch = 0.0f32;
    let in_hill = exit0.y != exit1.y;
    if in_hill {
        let in_position = block_bottom_center + horizontal_in;
        let distance_from_in = (in_position - target_position).length();
        target_position.y += distance_from_in + 0.1;
        pitch = if flipped { 45.0 } else { -45.0 };
    } else {
        target_position.y += 0.1;
    }

    // Vanilla toggles the model flip when aligning across a near-180-degree
    // yaw boundary, then reverses the hill pitch as well.
    let yaw_difference = (yaw - f64::from(current_yaw)).abs();
    if (175.0..=185.0).contains(&yaw_difference) {
        flipped = !flipped;
        yaw -= 180.0;
        pitch *= -1.0;
    }

    InitialRailAlignment {
        position: target_position,
        yaw: (yaw as f32) % 360.0,
        pitch: pitch.clamp(-45.0, 45.0),
        flipped,
    }
}

fn is_descending(
    movement: Vector3<f64>,
    shape: rocketmc_data::block_properties::RailShape,
) -> bool {
    use rocketmc_data::block_properties::RailShape;
    match shape {
        RailShape::AscendingEast => movement.x < 0.0,
        RailShape::AscendingWest => movement.x > 0.0,
        RailShape::AscendingNorth => movement.z > 0.0,
        RailShape::AscendingSouth => movement.z < 0.0,
        _ => false,
    }
}

const GRAVITY: f64 = 0.04;
const RAIL_HEIGHT_OFFSET: f64 = 0.0625;

pub struct MinecartEntity {
    pub vehicle: VehicleEntity,
    kind: MinecartKind,
    /// Vanilla `OldMinecartBehavior` flips the cart model when its heading
    /// would otherwise jump by roughly 180 degrees.
    flipped: AtomicBool,
}

enum MinecartKind {
    Rideable(RideableMinecart),
    Chest(ChestMinecart),
    Furnace(FurnaceMinecart),
    Hopper(HopperMinecart),
    Tnt(TntMinecart),
    CommandBlock(CommandBlockMinecart),
    Other,
}

impl MinecartEntity {
    /// Applies vanilla 26.3 `NewMinecartBehavior.adjustToRails(..., true)`
    /// before the entity is spawned when the Minecart Improvements experiment
    /// is enabled. This prevents the client from receiving the default yaw and
    /// then seeing the cart snap to the rail direction on its first tick.
    pub fn adjust_to_rails_on_spawn(
        &self,
        rail_pos: BlockPos,
        shape: rocketmc_data::block_properties::RailShape,
    ) {
        let alignment = calculate_initial_rail_alignment(
            self.vehicle.entity.pos.load(),
            self.vehicle.entity.velocity.load(),
            rail_pos,
            shape,
            self.vehicle.entity.yaw.load(),
            self.flipped.load(Ordering::Relaxed),
        );
        self.flipped.store(alignment.flipped, Ordering::Relaxed);
        self.vehicle.entity.set_pos(alignment.position);
        self.vehicle
            .entity
            .set_rotation(alignment.yaw, alignment.pitch);
    }

    pub fn new(mut entity: Entity) -> Self {
        entity.blocks_building = true;
        let kind = match entity.entity_type.id {
            id if id == EntityType::MINECART.id => MinecartKind::Rideable(RideableMinecart),
            id if id == EntityType::CHEST_MINECART.id => MinecartKind::Chest(ChestMinecart::new()),
            id if id == EntityType::FURNACE_MINECART.id => {
                MinecartKind::Furnace(FurnaceMinecart::new())
            }
            id if id == EntityType::HOPPER_MINECART.id => {
                MinecartKind::Hopper(HopperMinecart::new())
            }
            id if id == EntityType::TNT_MINECART.id => MinecartKind::Tnt(TntMinecart::new()),
            id if id == EntityType::COMMAND_BLOCK_MINECART.id => {
                MinecartKind::CommandBlock(CommandBlockMinecart::new())
            }
            _ => MinecartKind::Other,
        };
        Self {
            vehicle: VehicleEntity::new(entity),
            kind,
            flipped: AtomicBool::new(false),
        }
    }

    const fn container(&self) -> Option<&Arc<ChestVehicleInventory>> {
        match &self.kind {
            MinecartKind::Chest(minecart) => Some(minecart.inventory()),
            MinecartKind::Hopper(minecart) => Some(minecart.inventory()),
            _ => None,
        }
    }

    /// Vanilla detector-rail comparator source: a command-block minecart
    /// exposes its last command's success count (checked before container
    /// carts); `None` for every other cart kind.
    #[must_use]
    pub fn command_success_count(&self) -> Option<u32> {
        match &self.kind {
            MinecartKind::CommandBlock(minecart) => Some(minecart.success_count()),
            _ => None,
        }
    }

    const fn drop_item(&self) -> Option<&'static Item> {
        match &self.kind {
            MinecartKind::Chest(_) => Some(&Item::CHEST_MINECART),
            MinecartKind::Furnace(_) => Some(&Item::FURNACE_MINECART),
            MinecartKind::Hopper(_) => Some(&Item::HOPPER_MINECART),
            MinecartKind::Tnt(_) => Some(&Item::TNT_MINECART),
            // Vanilla `MinecartCommandBlock.getDropItem` drops a plain
            // minecart item.
            MinecartKind::CommandBlock(_) => Some(&Item::MINECART),
            _ => None,
        }
    }
}

const LOWERED_PASSENGER_ATTACHMENT: Vector3<f64> = Vector3::new(0.0, 0.0, 0.0);

impl EntityBase for MinecartEntity {
    fn get_container(&self) -> Option<Arc<dyn rocketmc_inventory::Inventory>> {
        let inventory = Arc::clone(self.container()?);
        Some(inventory as Arc<dyn rocketmc_inventory::Inventory>)
    }

    fn passenger_attachment_point(
        &self,
        passenger: &dyn EntityBase,
        _index: usize,
    ) -> Option<Vector3<f64>> {
        let passenger_type = passenger.get_entity().entity_type;
        (passenger_type == &EntityType::VILLAGER || passenger_type == &EntityType::WANDERING_TRADER)
            .then_some(LOWERED_PASSENGER_ATTACHMENT)
    }

    fn write_custom_nbt(&self, nbt: &mut NbtCompound) {
        match &self.kind {
            MinecartKind::Chest(minecart) => minecart.write_nbt(nbt),
            MinecartKind::Furnace(minecart) => minecart.write_nbt(nbt),
            MinecartKind::Hopper(minecart) => minecart.write_nbt(nbt),
            MinecartKind::Tnt(minecart) => minecart.write_nbt(nbt),
            MinecartKind::CommandBlock(minecart) => minecart.write_nbt(nbt),
            MinecartKind::Rideable(_) | MinecartKind::Other => {}
        }
    }

    fn read_custom_nbt(&self, nbt: &NbtCompound) {
        match &self.kind {
            MinecartKind::Chest(minecart) => minecart.read_nbt(nbt),
            MinecartKind::Furnace(minecart) => minecart.read_nbt(nbt),
            MinecartKind::Hopper(minecart) => minecart.read_nbt(nbt),
            MinecartKind::Tnt(minecart) => minecart.read_nbt(nbt),
            MinecartKind::CommandBlock(minecart) => {
                minecart.read_nbt(&self.vehicle.entity, nbt);
            }
            MinecartKind::Rideable(_) | MinecartKind::Other => {}
        }
    }

    #[allow(clippy::too_many_lines)]
    fn tick(&self, caller: &dyn EntityBase, _server: &Server) {
        // Vanilla derives the cart heading from its displacement during this
        // tick, so retain the pre-movement position and yaw.
        let previous_position = self.vehicle.entity.pos.load();
        let previous_yaw = self.vehicle.entity.yaw.load();
        self.vehicle.tick();
        if let MinecartKind::Furnace(minecart) = &self.kind {
            minecart.tick(&self.vehicle.entity);
        }

        let world = self.vehicle.entity.world.load();
        let pos = self.vehicle.entity.pos.load();
        let mut block_pos = BlockPos(Vector3::new(
            pos.x.floor() as i32,
            pos.y.floor() as i32,
            pos.z.floor() as i32,
        ));

        let (mut block, mut state_id) = world.get_block_and_state_id(&block_pos);

        // Vanilla `OldMinecartBehavior`: a rail in the block directly below
        // takes precedence (`yt--`), so carts on descending slopes and stacked
        // rails follow the lower track.
        let below_block_pos = BlockPos(Vector3::new(
            block_pos.0.x,
            block_pos.0.y - 1,
            block_pos.0.z,
        ));
        let (below_block, below_state_id) = world.get_block_and_state_id(&below_block_pos);
        let is_rail_block = |id: rocketmc_data::BlockId| {
            id == Block::RAIL.id
                || id == Block::POWERED_RAIL.id
                || id == Block::DETECTOR_RAIL.id
                || id == Block::ACTIVATOR_RAIL.id
        };
        if is_rail_block(below_block.id) {
            block_pos = below_block_pos;
            block = below_block;
            state_id = below_state_id;
        }

        let is_powered_rail = block.id == Block::POWERED_RAIL.id;
        let is_activator_rail = block.id == Block::ACTIVATOR_RAIL.id;
        let is_on_rails = is_rail_block(block.id);

        if is_powered_rail || is_activator_rail {
            let props = PoweredRailLikeProperties::from_state_id(state_id);
            let powered = props.powered;

            if is_activator_rail && let MinecartKind::Hopper(minecart) = &self.kind {
                minecart.set_enabled(!powered);
            }
        } else if block.id == Block::DETECTOR_RAIL.id
            && let Some(server) = world.server.upgrade()
        {
            world.block_registry.on_entity_collision(
                block,
                &world,
                self,
                &block_pos,
                world.get_block_state(&block_pos),
                &server,
            );
        }

        if is_powered_rail || is_activator_rail {
            let props = PoweredRailLikeProperties::from_state_id(state_id);
            let powered = props.powered;

            if powered {
                if is_powered_rail {
                    // Vanilla `OldMinecartBehavior` powerTrack boost: with
                    // horizontal speed > 0.01 the cart accelerates *along its
                    // current horizontal motion* by 0.06 (no cap, y untouched):
                    // `vec.add(vec.x / speedLength * 0.06, 0, vec.z / speedLength * 0.06)`.
                    let mut velocity = self.vehicle.entity.velocity.load();
                    let speed_length = velocity.x.hypot(velocity.z);
                    if speed_length > 0.01 {
                        velocity.x += velocity.x / speed_length * 0.06;
                        velocity.z += velocity.z / speed_length * 0.06;
                    } else {
                        // Slow start: vanilla pushes ±0.02 on the single rail
                        // axis, away from an adjacent redstone-conductor block
                        // (`isRedstoneConductor(pos.west()/east()/north()/south())`);
                        // ascending shapes get no push at all. Using the cart's
                        // yaw here launched carts diagonally at ~7x vanilla
                        // speed.
                        use rocketmc_data::block_properties::RailShapeStraight;
                        let mut dx = velocity.x;
                        let mut dz = velocity.z;
                        match PoweredRailLikeProperties::from_state_id(state_id).shape {
                            RailShapeStraight::EastWest => {
                                let west_pos = BlockPos(Vector3::new(
                                    block_pos.0.x - 1,
                                    block_pos.0.y,
                                    block_pos.0.z,
                                ));
                                let east_pos = BlockPos(Vector3::new(
                                    block_pos.0.x + 1,
                                    block_pos.0.y,
                                    block_pos.0.z,
                                ));
                                if world.get_block_state(&west_pos).is_full_cube() {
                                    dx = 0.02;
                                } else if world.get_block_state(&east_pos).is_full_cube() {
                                    dx = -0.02;
                                }
                            }
                            RailShapeStraight::NorthSouth => {
                                let north_pos = BlockPos(Vector3::new(
                                    block_pos.0.x,
                                    block_pos.0.y,
                                    block_pos.0.z - 1,
                                ));
                                let south_pos = BlockPos(Vector3::new(
                                    block_pos.0.x,
                                    block_pos.0.y,
                                    block_pos.0.z + 1,
                                ));
                                if world.get_block_state(&north_pos).is_full_cube() {
                                    dz = 0.02;
                                } else if world.get_block_state(&south_pos).is_full_cube() {
                                    dz = -0.02;
                                }
                            }
                            RailShapeStraight::AscendingEast
                            | RailShapeStraight::AscendingWest
                            | RailShapeStraight::AscendingNorth
                            | RailShapeStraight::AscendingSouth => {}
                        }
                        velocity.x = dx;
                        velocity.z = dz;
                    }
                    self.vehicle.entity.velocity.store(velocity);
                    self.vehicle.entity.send_velocity();
                } else if is_activator_rail {
                    match &self.kind {
                        MinecartKind::Tnt(minecart) => {
                            minecart.prime(&self.vehicle.entity, 80);
                        }
                        // Vanilla `MinecartCommandBlock.activateMinecart`: run
                        // the cart's command with the 4-tick activation delay
                        // when the cart is on a powered activator rail.
                        MinecartKind::CommandBlock(minecart) => {
                            if let Some(server) = world.server.upgrade() {
                                minecart.activate(&self.vehicle.entity, powered, &server);
                            }
                        }
                        MinecartKind::Rideable(_) => {
                            // Do not call remove_passenger_sync while holding
                            // `passengers`: that method locks the same mutex.
                            // Keeping the IDs lets the guard drop before each
                            // removal and avoids the activator-rail deadlock.
                            let passenger_ids = self
                                .vehicle
                                .entity
                                .passengers
                                .try_lock()
                                .map(|passengers| {
                                    passengers
                                        .iter()
                                        .map(|passenger| passenger.get_entity().entity_id)
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            for passenger_id in passenger_ids {
                                self.vehicle.entity.remove_passenger_sync(passenger_id);
                            }
                            if self.vehicle.get_hurt_time() == 0 {
                                self.vehicle.set_hurt_dir(-self.vehicle.get_hurt_dir());
                                self.vehicle.set_hurt_time(10);
                                self.vehicle.set_damage(50.0);
                                self.vehicle.send_wobble_metadata();
                            }
                        }
                        _ => {}
                    }
                }
            } else if is_powered_rail {
                // Vanilla `OldMinecartBehavior` haltTrack: a stationary
                // unpowered rail zeroes a cart whose *horizontal* speed is
                // below 0.03, otherwise halves x/z and zeroes y — the
                // threshold is tested before the scaling.
                let mut velocity = self.vehicle.entity.velocity.load();
                if velocity.x.hypot(velocity.z) < 0.03 {
                    velocity = Vector3::new(0.0, 0.0, 0.0);
                } else {
                    velocity.x *= 0.5;
                    velocity.y = 0.0;
                    velocity.z *= 0.5;
                }
                self.vehicle.entity.velocity.store(velocity);
                self.vehicle.entity.send_velocity();
            }
        }

        if let MinecartKind::Tnt(minecart) = &self.kind
            && minecart.tick(&self.vehicle.entity)
        {
            return;
        }

        let mut velocity = self.vehicle.entity.velocity.load();

        let mut has_driver = false;
        let mut driver_input = 0;
        let mut driver_yaw = 0.0f32;

        if let Ok(passengers) = self.vehicle.entity.passengers.try_lock()
            && let Some(passenger) = passengers.first()
            && let Some(player) = passenger.get_player()
        {
            driver_input = player.last_input.load(Ordering::Relaxed);
            driver_yaw = player.get_entity().yaw.load();
            has_driver = true;
        }

        if has_driver && is_on_rails {
            let forward = driver_input & SPlayerInput::FORWARD != 0;
            let backward = driver_input & SPlayerInput::BACKWARD != 0;

            let mut force_dir = Vector3::new(0.0, 0.0, 0.0);
            if forward {
                let yaw_rad = f64::from(driver_yaw).to_radians();
                force_dir.x = -yaw_rad.sin();
                force_dir.z = yaw_rad.cos();
            } else if backward {
                let yaw_rad = f64::from(driver_yaw).to_radians();
                force_dir.x = yaw_rad.sin();
                force_dir.z = -yaw_rad.cos();
            }

            if forward || backward {
                velocity.x += force_dir.x * 0.02;
                velocity.z += force_dir.z * 0.02;

                let speed = velocity.x.hypot(velocity.z);
                if speed > 0.15 {
                    #[allow(clippy::suboptimal_flops)]
                    let old_speed = self
                        .vehicle
                        .entity
                        .velocity
                        .load()
                        .x
                        .hypot(self.vehicle.entity.velocity.load().z);

                    let max_speed = old_speed.clamp(0.15, 0.4);
                    if speed > max_speed {
                        velocity.x = (velocity.x / speed) * max_speed;
                        velocity.z = (velocity.z / speed) * max_speed;
                    }
                }
                self.vehicle.entity.velocity.store(velocity);
                self.vehicle.entity.send_velocity();
            }
        }

        let mut velocity = self.vehicle.entity.velocity.load();
        // Horizontal direction of the rail under the cart (exit0 -> exit1).
        let mut rail_axis: Option<(f64, f64)> = None;

        if is_on_rails {
            use rocketmc_data::block_properties::RailLikeProperties;
            use rocketmc_data::block_properties::{RailShape, RailShapeStraight};

            let shape = if block.id == Block::RAIL.id {
                let props = RailLikeProperties::from_state_id(state_id);
                props.shape
            } else {
                let props = PoweredRailLikeProperties::from_state_id(state_id);
                match props.shape {
                    RailShapeStraight::NorthSouth => RailShape::NorthSouth,
                    RailShapeStraight::EastWest => RailShape::EastWest,
                    RailShapeStraight::AscendingEast => RailShape::AscendingEast,
                    RailShapeStraight::AscendingWest => RailShape::AscendingWest,
                    RailShapeStraight::AscendingNorth => RailShape::AscendingNorth,
                    RailShapeStraight::AscendingSouth => RailShape::AscendingSouth,
                }
            };

            let pos = self.vehicle.entity.pos.load();

            // `exit0`/`exit1` are the vanilla `AbstractMinecart.exits` halves.
            let (exit0, exit1) = get_exits(shape);
            let exit0 = exit0.multiply(0.5, 0.5, 0.5);
            let exit1 = exit1.multiply(0.5, 0.5, 0.5);
            rail_axis = Some((exit1.x - exit0.x, exit1.z - exit0.z));

            // Vanilla `OldMinecartBehavior.getPos`: the cart is projected onto
            // the rail line between the two exits, with the Y following the
            // slope (`y0/y1 = railY + 0.0625 + exit.y`, progress along the
            // track, then the end adjustments `+1` descending / `+0.5`
            // ascending). The previous code kept the entity Y unchanged on
            // ascending rails, so carts never climbed or descended slopes
            // and warped a full block when reaching flat rail again.
            let x0 = f64::from(block_pos.0.x) + 0.5 + exit0.x;
            let y0 = f64::from(block_pos.0.y) + RAIL_HEIGHT_OFFSET + exit0.y;
            let z0 = f64::from(block_pos.0.z) + 0.5 + exit0.z;
            let x1 = f64::from(block_pos.0.x) + 0.5 + exit1.x;
            let y1 = f64::from(block_pos.0.y) + RAIL_HEIGHT_OFFSET + exit1.y;
            let z1 = f64::from(block_pos.0.z) + 0.5 + exit1.z;

            let x_d = x1 - x0;
            let y_d = (y1 - y0) * 2.0;
            let z_d = z1 - z0;

            let progress = if x_d == 0.0 {
                pos.z - f64::from(block_pos.0.z)
            } else if z_d == 0.0 {
                pos.x - f64::from(block_pos.0.x)
            } else {
                let xx = pos.x - x0;
                let zz = pos.z - z0;
                (xx * x_d + zz * z_d) * 2.0
            };

            let mut new_y = y0 + y_d * progress;
            if y_d < 0.0 {
                new_y += 1.0;
            } else if y_d > 0.0 {
                new_y += 0.5;
            }

            let target_position = Vector3::new(x0 + x_d * progress, new_y, z0 + z_d * progress);
            self.vehicle.entity.set_pos(target_position);

            velocity = move_along_track(velocity, exit0, exit1);
            velocity.y = 0.0;
            self.vehicle.entity.velocity.store(velocity);
        } else if !self.vehicle.entity.on_ground.load(Ordering::Relaxed) {
            velocity.y -= GRAVITY;
            self.vehicle.entity.velocity.store(velocity);
        }

        if velocity.length() > 0.001 {
            self.move_entity(caller, velocity);

            if let MinecartKind::Tnt(minecart) = &self.kind
                && self
                    .vehicle
                    .entity
                    .horizontal_collision
                    .load(Ordering::Relaxed)
                && velocity.x.mul_add(velocity.x, velocity.z * velocity.z) >= 0.01
            {
                minecart.explode(
                    &self.vehicle.entity,
                    velocity.x.mul_add(velocity.x, velocity.z * velocity.z),
                );
                return;
            }

            #[allow(clippy::useless_let_if_seq)]
            let mut friction = 0.95; // Vanilla minecart air drag

            if is_on_rails {
                let has_passengers = self
                    .vehicle
                    .entity
                    .passengers
                    .try_lock()
                    .is_ok_and(|p| !p.is_empty());
                // Vanilla `OldMinecartBehavior.getSlowdownFactor`: 0.997 when
                // the cart is occupied, 0.96 when empty.
                friction = if has_passengers { 0.997 } else { 0.96 };
            } else {
                let below_block_pos = BlockPos(Vector3::new(
                    block_pos.0.x,
                    block_pos.0.y - 1,
                    block_pos.0.z,
                ));
                let below_block = world.get_block(&below_block_pos);

                let is_on_ground = self.vehicle.entity.on_ground.load(Ordering::Relaxed)
                    || (below_block.id != Block::AIR.id
                        && below_block.id != Block::WATER.id
                        && below_block.id != Block::LAVA.id);
                let is_in_water = self.vehicle.entity.touching_water.load(Ordering::Relaxed)
                    || below_block.id == Block::WATER.id;

                if is_on_ground {
                    friction = 0.5;
                } else if is_in_water {
                    friction = 0.95;
                }
            }

            let mut next_vel = if is_on_rails && let MinecartKind::Furnace(minecart) = &self.kind {
                minecart.velocity(&self.vehicle.entity, velocity)
            } else if is_on_rails && let Some(inventory) = self.container() {
                container::velocity(&self.vehicle.entity, inventory, velocity)
            } else {
                velocity.multiply(friction, friction, friction)
            };
            if next_vel.length() < 0.005 {
                next_vel = Vector3::new(0.0, 0.0, 0.0);
            }
            self.vehicle.entity.velocity.store(next_vel);
            if next_vel.length_squared() == 0.0 {
                self.vehicle.entity.send_velocity();
            }
        }

        if let MinecartKind::Hopper(minecart) = &self.kind {
            minecart.tick(&self.vehicle.entity);
        }

        // Match vanilla 26.3 `OldMinecartBehavior`: yaw follows horizontal
        // displacement, and a flip prevents an abrupt 180-degree model turn.
        // The default controller keeps minecart pitch at zero; slope pitch is
        // part of the experimental new controller, not this vanilla path.
        let current_position = self.vehicle.entity.pos.load();
        let dx = previous_position.x - current_position.x;
        let dz = previous_position.z - current_position.z;
        let mut yaw = previous_yaw;
        if dx.mul_add(dx, dz * dz) > 0.001 {
            yaw = dz.atan2(dx).to_degrees() as f32;
            if self.flipped.load(Ordering::Relaxed) {
                yaw += 180.0;
            }
        }

        // A cart that did not move this tick keeps its old yaw, so a freshly
        // placed / dispensed / spawned cart sat across the track. Turn it to
        // lie along the rail it is on (either direction, whichever is closer).
        if dx.mul_add(dx, dz * dz) <= 0.001
            && let Some((axis_x, axis_z)) = rail_axis
            && axis_x.hypot(axis_z) > 1.0e-6
        {
            let axis_yaw = axis_z.atan2(axis_x).to_degrees() as f32;
            let mut turn = rocketmc_util::math::wrap_degrees(axis_yaw - previous_yaw);
            if turn > 90.0 {
                turn -= 180.0;
            } else if turn < -90.0 {
                turn += 180.0;
            }
            if turn.abs() > 0.5 {
                yaw = previous_yaw + turn;
            }
        }

        let yaw_delta = rocketmc_util::math::wrap_degrees(yaw - previous_yaw);
        if yaw_delta < -170.0 || yaw_delta >= 170.0 {
            yaw += 180.0;
            self.flipped.fetch_xor(true, Ordering::Relaxed);
        }
        self.vehicle.entity.set_rotation(yaw % 360.0, 0.0);
    }

    fn get_entity(&self) -> &Entity {
        &self.vehicle.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        None
    }

    fn is_pushable(&self) -> bool {
        true
    }

    #[allow(clippy::too_many_lines)]
    fn push(&self, entity: &dyn EntityBase) {
        let self_entity = self.get_entity();
        let other_entity = entity.get_entity();

        if self_entity.no_physics.load(Ordering::Relaxed)
            || other_entity.no_physics.load(Ordering::Relaxed)
        {
            return;
        }

        {
            let passengers = self_entity
                .passengers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if passengers
                .iter()
                .any(|p| p.get_entity().entity_id == other_entity.entity_id)
            {
                return;
            }
        }
        {
            let passengers = other_entity
                .passengers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if passengers
                .iter()
                .any(|p| p.get_entity().entity_id == self_entity.entity_id)
            {
                return;
            }
        }

        let mut xa = other_entity.pos.load().x - self_entity.pos.load().x;
        let mut za = other_entity.pos.load().z - self_entity.pos.load().z;
        let mut dd = xa * xa + za * za;
        if dd >= 1.0E-4 {
            dd = dd.sqrt();
            xa /= dd;
            za /= dd;
            let mut pow = 1.0 / dd;
            if pow > 1.0 {
                pow = 1.0;
            }
            xa *= pow;
            za *= pow;
            xa *= 0.1;
            za *= 0.1;
            xa *= 0.5;
            za *= 0.5;

            let is_other_minecart = other_entity.entity_type.id == EntityType::MINECART.id
                || other_entity.entity_type.id == EntityType::CHEST_MINECART.id
                || other_entity.entity_type.id == EntityType::COMMAND_BLOCK_MINECART.id
                || other_entity.entity_type.id == EntityType::FURNACE_MINECART.id
                || other_entity.entity_type.id == EntityType::HOPPER_MINECART.id
                || other_entity.entity_type.id == EntityType::SPAWNER_MINECART.id
                || other_entity.entity_type.id == EntityType::TNT_MINECART.id;

            if is_other_minecart {
                let xo = self_entity.velocity.load().x;
                let zo = self_entity.velocity.load().z;

                let dir = Vector3::new(xo, 0.0, zo).normalize();
                let facing = Vector3::new(
                    f64::from(self_entity.yaw.load().to_radians().cos()),
                    0.0,
                    f64::from(self_entity.yaw.load().to_radians().sin()),
                )
                .normalize();

                let dot = dir.dot(&facing).abs();
                if dot >= 0.8 {
                    let vel = self_entity.velocity.load();
                    let ovel = other_entity.velocity.load();

                    let is_self_furnace =
                        self_entity.entity_type.id == EntityType::FURNACE_MINECART.id;
                    let is_other_furnace =
                        other_entity.entity_type.id == EntityType::FURNACE_MINECART.id;

                    if is_other_furnace && !is_self_furnace {
                        self_entity.velocity.store(vel.multiply(0.2, 1.0, 0.2));
                        let mut new_self_vel = self_entity.velocity.load();
                        new_self_vel.x += ovel.x - xa;
                        new_self_vel.z += ovel.z - za;
                        self_entity.velocity.store(new_self_vel);
                        self_entity.send_velocity();

                        other_entity.velocity.store(ovel.multiply(0.95, 1.0, 0.95));
                        other_entity.send_velocity();
                    } else if !is_other_furnace && is_self_furnace {
                        other_entity.velocity.store(ovel.multiply(0.2, 1.0, 0.2));
                        let mut new_other_vel = other_entity.velocity.load();
                        new_other_vel.x += vel.x + xa;
                        new_other_vel.z += vel.z + za;
                        other_entity.velocity.store(new_other_vel);
                        other_entity.send_velocity();

                        self_entity.velocity.store(vel.multiply(0.95, 1.0, 0.95));
                        self_entity.send_velocity();
                    } else {
                        #[allow(clippy::manual_midpoint)]
                        let xdd = (ovel.x + vel.x) / 2.0;
                        #[allow(clippy::manual_midpoint)]
                        let zdd = (ovel.z + vel.z) / 2.0;

                        self_entity.velocity.store(vel.multiply(0.2, 1.0, 0.2));
                        let mut new_self_vel = self_entity.velocity.load();
                        new_self_vel.x += xdd - xa;
                        new_self_vel.z += zdd - za;
                        self_entity.velocity.store(new_self_vel);
                        self_entity.send_velocity();

                        other_entity.velocity.store(ovel.multiply(0.2, 1.0, 0.2));
                        let mut new_other_vel = other_entity.velocity.load();
                        new_other_vel.x += xdd + xa;
                        new_other_vel.z += zdd + za;
                        other_entity.velocity.store(new_other_vel);
                        other_entity.send_velocity();
                    }
                }
            } else {
                // Vanilla `AbstractMinecart.push`
                self_entity.push_by(Vector3::new(-xa, 0.0, -za));
                other_entity.push_by(Vector3::new(xa / 4.0, 0.0, za / 4.0));
            }
        }
    }

    fn is_collidable(&self, _entity: Option<Box<dyn EntityBase>>) -> bool {
        true
    }

    fn init_data_tracker(&self) {
        self.vehicle.send_wobble_metadata();
        match &self.kind {
            MinecartKind::Furnace(minecart) => {
                minecart.init_data_tracker(&self.vehicle.entity);
            }
            MinecartKind::CommandBlock(minecart) => {
                minecart.init_data_tracker(&self.vehicle.entity);
            }
            _ => {}
        }
    }

    fn can_hit(&self) -> bool {
        self.vehicle.entity.is_alive()
    }

    fn damage_with_context(
        &self,
        _caller: &dyn EntityBase,
        amount: f32,
        damage_type: DamageType,
        _position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        cause: Option<&dyn EntityBase>,
    ) -> bool {
        // Vanilla `source.getEntity()` is the owner (the arrow's shooter).
        let creative = cause
            .or(source)
            .and_then(EntityBase::get_player)
            .is_some_and(|player| player.gamemode.load() == GameMode::Creative);

        if let MinecartKind::Tnt(minecart) = &self.kind
            && damage_type == DamageType::ARROW
            && source.is_some_and(|arrow| arrow.get_entity().is_on_fire())
        {
            // Vanilla `MinecartTNT.hurtServer`: the *arrow* (direct entity)
            // must be burning, and its speed (not the owner's) scales the blast.
            let projectile_speed_squared = source
                .map(|arrow| arrow.get_entity().velocity.load().length_squared())
                .unwrap_or_default();
            minecart.explode(&self.vehicle.entity, projectile_speed_squared);
            if self.vehicle.entity.is_removed() {
                return true;
            }
        }

        let will_break = self.vehicle.entity.is_alive()
            && (creative || self.vehicle.get_damage() + amount * 10.0 > 40.0);

        if let MinecartKind::Tnt(minecart) = &self.kind
            && will_break
            && !creative
        {
            let velocity = self.vehicle.entity.velocity.load();
            let speed_squared = velocity.x.mul_add(velocity.x, velocity.z * velocity.z);
            let ignites = damage_type.has_tag(&tag::DamageType::MINECRAFT_IS_FIRE)
                || damage_type.has_tag(&tag::DamageType::MINECRAFT_IS_EXPLOSION)
                || self.vehicle.entity.fire_ticks.load(Ordering::Relaxed) > 0;
            if ignites || speed_squared >= 0.01 {
                self.vehicle.apply_damage_wobble(amount);
                let fuse = rand::rng().random_range(0..20) + rand::rng().random_range(0..20);
                if self
                    .vehicle
                    .entity
                    .world
                    .load()
                    .level_info
                    .load()
                    .game_rules
                    .tnt_explodes
                {
                    minecart.prime(&self.vehicle.entity, fuse);
                } else {
                    minecart.set_fuse(fuse);
                }
                return true;
            }
        }

        let damaged = self.vehicle.damage_with_context(amount, source);

        if will_break && !creative && self.vehicle.entity.is_removed() {
            let world = self.vehicle.entity.world.load();
            if world.level_info.load().game_rules.entity_drops {
                let position = self.vehicle.entity.block_pos.load();
                if let Some(container) = self.container()
                    && container.claim_drops()
                {
                    container.unpack_loot(&crate::world::loot::LootContextParameters {
                        world: Some(&world),
                        position: Some(self.vehicle.entity.pos.load()),
                        ..Default::default()
                    });
                    let inventory: Arc<dyn Inventory> = container.clone();
                    world.scatter_inventory(&position, &inventory);
                }
                if let Some(item) = self.drop_item() {
                    world.drop_stack(&position, ItemStack::new(1, item));
                }
            }
        }

        damaged
    }

    fn interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        match &self.kind {
            MinecartKind::Chest(minecart) => {
                minecart.interact(&self.vehicle.entity, player);
                true
            }
            MinecartKind::Furnace(minecart) => {
                minecart.interact(&self.vehicle.entity, player, item_stack)
            }
            MinecartKind::Hopper(minecart) => {
                minecart.interact(&self.vehicle.entity, player);
                true
            }
            MinecartKind::Rideable(_) => RideableMinecart::interact(&self.vehicle.entity, player),
            // The command editor UI is not implemented; the cart keeps its
            // command from NBT and never boards players (vanilla behaviour).
            MinecartKind::CommandBlock(minecart) => minecart.interact(player, item_stack),
            // Vanilla `MinecartTNT.interact`: creeper igniters (flint and
            // steel, fire charge) prime the fuse; the item is damaged or
            // consumed unless the player is in creative mode.
            MinecartKind::Tnt(minecart) => {
                let item_id = item_stack.item.id;
                if item_id != Item::FLINT_AND_STEEL.id && item_id != Item::FIRE_CHARGE.id {
                    return false;
                }
                minecart.prime(&self.vehicle.entity, 80);
                if player.gamemode.load() != GameMode::Creative {
                    if item_id == Item::FIRE_CHARGE.id {
                        item_stack.decrement_unless_creative(player.gamemode.load(), 1);
                    } else {
                        let _ = item_stack.damage_item(1);
                    }
                }
                true
            }
            MinecartKind::Other => false,
        }
    }

    fn move_entity(&self, caller: &dyn EntityBase, motion: Vector3<f64>) {
        let to_position = self.vehicle.entity.pos.load().add(&motion);
        self.vehicle.entity.move_entity(caller, motion);
        let entity_id = self.vehicle.entity.entity_id;
        let world = self.vehicle.entity.world.load().clone();
        if let Some(dyn_self) = world.get_entity_by_id(entity_id) {
            let should_continue = dyn_self.push_entities(caller);
            if should_continue {
                let current_pos = dyn_self.get_entity().pos.load();
                let back_motion = to_position.sub(&current_pos);
                dyn_self.get_entity().move_entity(caller, back_motion);
            }
        }
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{calculate_initial_rail_alignment, move_along_track};
    use rocketmc_data::block_properties::RailShape;
    use rocketmc_util::math::{position::BlockPos, vector3::Vector3};

    #[test]
    fn curved_rail_velocity_follows_the_exit_tangent_in_both_directions() {
        let exit0 = Vector3::new(0.0, 0.0, 1.0);
        let exit1 = Vector3::new(1.0, 0.0, 0.0);
        let diagonal = 0.25 / 2.0_f64.sqrt();

        let eastbound = move_along_track(Vector3::new(0.25, 0.0, 0.0), exit0, exit1);
        assert!((eastbound.x - diagonal).abs() < 1e-10);
        assert!((eastbound.z + diagonal).abs() < 1e-10);

        let westbound = move_along_track(Vector3::new(0.0, 0.0, 0.25), exit0, exit1);
        assert!((westbound.x + diagonal).abs() < 1e-10);
        assert!((westbound.z - diagonal).abs() < 1e-10);
    }

    #[test]
    fn rail_tangent_caps_horizontal_speed_at_two_blocks_per_tick() {
        let velocity = move_along_track(
            Vector3::new(3.0, 0.4, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        assert!((velocity.x.hypot(velocity.z) - 2.0).abs() < 1e-10);
        assert!((velocity.y - 0.4).abs() < 1e-10);
    }
    #[test]
    fn initial_rail_alignment_matches_experimental_minecart_spawn_rules() {
        let rail_pos = BlockPos::new(10, 64, -3);
        let spawn = Vector3::new(10.5, 64.0625, -2.5);
        let velocity = Vector3::new(0.0, 0.0, 0.0);

        let north_south = calculate_initial_rail_alignment(
            spawn,
            velocity,
            rail_pos,
            RailShape::NorthSouth,
            0.0,
            false,
        );
        assert_eq!(north_south.position, Vector3::new(10.5, 64.1, -2.5));
        assert!((north_south.yaw - 270.0).abs() < 1e-5);
        assert_eq!(north_south.pitch, 0.0);

        let east_west = calculate_initial_rail_alignment(
            spawn,
            velocity,
            rail_pos,
            RailShape::EastWest,
            0.0,
            false,
        );
        assert_eq!(east_west.position, Vector3::new(10.5, 64.1, -2.5));
        assert!(east_west.yaw.abs() < 1e-5);

        let ascending_east = calculate_initial_rail_alignment(
            spawn,
            velocity,
            rail_pos,
            RailShape::AscendingEast,
            0.0,
            false,
        );
        assert!((ascending_east.position.y - 64.6).abs() < 1e-10);
        assert_eq!(ascending_east.pitch, -45.0);

        let south_east = calculate_initial_rail_alignment(
            spawn,
            velocity,
            rail_pos,
            RailShape::SouthEast,
            0.0,
            false,
        );
        assert!((south_east.position.x - 10.75).abs() < 1e-10);
        assert!((south_east.position.z - -2.25).abs() < 1e-10);
        assert!((south_east.yaw - 225.0).abs() < 1e-5);
    }

    #[test]
    fn every_rail_shape_produces_finite_initial_transform() {
        let rail_pos = BlockPos::new(0, 64, 0);
        let spawn = Vector3::new(0.5, 64.5625, 0.5);
        for shape in [
            RailShape::NorthSouth,
            RailShape::EastWest,
            RailShape::AscendingEast,
            RailShape::AscendingWest,
            RailShape::AscendingNorth,
            RailShape::AscendingSouth,
            RailShape::SouthEast,
            RailShape::SouthWest,
            RailShape::NorthWest,
            RailShape::NorthEast,
        ] {
            let aligned = calculate_initial_rail_alignment(
                spawn,
                Vector3::new(0.0, 0.0, 0.0),
                rail_pos,
                shape,
                0.0,
                false,
            );
            assert!(aligned.position.x.is_finite());
            assert!(aligned.position.y.is_finite());
            assert!(aligned.position.z.is_finite());
            assert!(aligned.yaw.is_finite());
            assert!(aligned.pitch.is_finite());
        }
    }
}
