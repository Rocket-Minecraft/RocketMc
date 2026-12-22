use rocketmc_protocol::java::client::play::{
    CInitializeWorldBorder, CSetBorderCenter, CSetBorderLerpSize, CSetBorderSize,
    CSetBorderWarningDelay, CSetBorderWarningDistance,
};
use rocketmc_util::math::boundingbox::BoundingBox;
use std::sync::{Arc, PoisonError};

use crate::entity::Entity;
use crate::net::java::JavaClient;
use crate::plugin::api::events::world::world_border_change::{
    WorldBorderChangeEvent, WorldBorderChangeType, WorldBorderSettings,
};

use super::World;

pub struct Worldborder {
    pub center_x: f64,
    pub center_z: f64,
    pub old_diameter: f64,
    pub new_diameter: f64,
    pub speed: i64,
    pub portal_teleport_boundary: i32,
    pub warning_blocks: i32,
    pub warning_time: i32,
    pub damage_per_block: f32,
    pub buffer: f32,
}

impl Worldborder {
    #[must_use]
    pub const fn new(
        x: f64,
        z: f64,
        diameter: f64,
        speed: i64,
        warning_blocks: i32,
        warning_time: i32,
    ) -> Self {
        Self {
            center_x: x,
            center_z: z,
            old_diameter: diameter,
            new_diameter: diameter,
            speed,
            portal_teleport_boundary: 29_999_984,
            warning_blocks,
            warning_time,
            damage_per_block: 0.0,
            buffer: 0.0,
        }
    }

    pub fn init_client(&self, client: &JavaClient) {
        if let Ok(data) = client.serialize_packet(&CInitializeWorldBorder::new(
            self.center_x,
            self.center_z,
            self.old_diameter,
            self.new_diameter,
            self.speed.into(),
            self.portal_teleport_boundary.into(),
            self.warning_blocks.into(),
            self.warning_time.into(),
        )) {
            client.try_enqueue_packet(data);
        }
    }

    /// The current settings of the border, as plugins see them.
    #[must_use]
    pub const fn settings(&self) -> WorldBorderSettings {
        WorldBorderSettings {
            center_x: self.center_x,
            center_z: self.center_z,
            diameter: self.new_diameter,
            warning_distance: self.warning_blocks,
            warning_time: self.warning_time,
            damage_buffer: self.buffer,
            damage_amount: self.damage_per_block,
        }
    }

    // The setters below are private on purpose: every change goes through
    // `World::change_border`, which fires `WorldBorderChangeEvent` first and
    // does so without holding the border lock.

    fn set_center(&mut self, world: &World, x: f64, z: f64) {
        self.center_x = x;
        self.center_z = z;

        world.broadcast_packet_all(&CSetBorderCenter::new(self.center_x, self.center_z));
    }

    fn set_diameter(&mut self, world: &World, diameter: f64, speed: Option<i64>) {
        self.old_diameter = self.new_diameter;
        self.new_diameter = diameter;

        match speed {
            Some(speed) => {
                world.broadcast_packet_all(&CSetBorderLerpSize::new(
                    self.old_diameter,
                    self.new_diameter,
                    speed.into(),
                ));
            }
            None => {
                world.broadcast_packet_all(&CSetBorderSize::new(self.new_diameter));
            }
        }
    }

    fn set_warning_delay(&mut self, world: &World, delay: i32) {
        self.warning_time = delay;

        world.broadcast_packet_all(&CSetBorderWarningDelay::new(self.warning_time.into()));
    }

    fn set_warning_distance(&mut self, world: &World, distance: i32) {
        self.warning_blocks = distance;

        world.broadcast_packet_all(&CSetBorderWarningDistance::new(self.warning_blocks.into()));
    }

    const fn set_damage_buffer(&mut self, buffer: f32) {
        self.buffer = buffer;
    }

    const fn set_damage_per_block(&mut self, damage: f32) {
        self.damage_per_block = damage;
    }

    fn reset(&mut self, world: &World, settings: &WorldBorderSettings) {
        self.center_x = settings.center_x;
        self.center_z = settings.center_z;
        self.old_diameter = settings.diameter;
        self.new_diameter = settings.diameter;
        self.speed = 0;
        self.portal_teleport_boundary = 29_999_984;
        self.warning_blocks = settings.warning_distance;
        self.warning_time = settings.warning_time;
        self.damage_per_block = settings.damage_amount;
        self.buffer = settings.damage_buffer;

        world.broadcast_packet_all(&CInitializeWorldBorder::new(
            self.center_x,
            self.center_z,
            self.old_diameter,
            self.new_diameter,
            self.speed.into(),
            self.portal_teleport_boundary.into(),
            self.warning_blocks.into(),
            self.warning_time.into(),
        ));
    }

    #[must_use]
    pub fn get_distance_to_border(&self, x: f64, z: f64) -> f64 {
        let half = self.new_diameter / 2.0;
        let from_west = x - (self.center_x - half);
        let from_east = self.center_x + half - x;
        let from_north = z - (self.center_z - half);
        let from_south = self.center_z + half - z;
        from_west.min(from_east).min(from_north).min(from_south)
    }

    #[must_use]
    pub fn is_within_bounds(&self, x: f64, z: f64, margin: f64) -> bool {
        let half = self.new_diameter / 2.0;
        x >= self.center_x - half - margin
            && x < self.center_x + half + margin
            && z >= self.center_z - half - margin
            && z < self.center_z + half + margin
    }

    #[must_use]
    pub fn is_inside_close_to_border(&self, entity: &Entity, bounding_box: &BoundingBox) -> bool {
        let size = (bounding_box.max.x - bounding_box.min.x)
            .abs()
            .max((bounding_box.max.z - bounding_box.min.z).abs())
            .max(1.0);
        let pos = entity.pos.load();
        self.get_distance_to_border(pos.x, pos.z) < size * 2.0
            && self.is_within_bounds(pos.x, pos.z, size)
    }

    #[must_use]
    pub fn collision_shape_contains(&self, bounding_box: &BoundingBox) -> bool {
        let half = self.new_diameter / 2.0;
        let min_x = (self.center_x - half).floor();
        let max_x = (self.center_x + half).ceil();
        let min_z = (self.center_z - half).floor();
        let max_z = (self.center_z + half).ceil();
        bounding_box.min.x >= min_x
            && bounding_box.max.x <= max_x
            && bounding_box.min.z >= min_z
            && bounding_box.max.z <= max_z
    }

    #[must_use]
    pub fn contains(&self, x: f64, z: f64) -> bool {
        self.is_within_bounds(x, z, 0.0)
    }

    #[must_use]
    pub fn contains_block(&self, x: i32, z: i32) -> bool {
        self.contains(f64::from(x), f64::from(z))
            && self.contains(f64::from(x + 1), f64::from(z + 1))
    }

    #[must_use]
    pub fn clamp_block(&self, x: i32, z: i32) -> (i32, i32) {
        let half = self.new_diameter / 2.0;
        // A border narrower than one block spans no block boundary, leaving `max`
        // below `min`. `Ord::clamp` panics on an inverted range, so collapse the
        // range onto the single block that holds the centre instead.
        let min_x = (self.center_x - half).floor() as i32;
        let max_x = ((self.center_x + half).floor() as i32 - 1).max(min_x);
        let min_z = (self.center_z - half).floor() as i32;
        let max_z = ((self.center_z + half).floor() as i32 - 1).max(min_z);
        (x.clamp(min_x, max_x), z.clamp(min_z, max_z))
    }

    /// Clamps a position into the border on the horizontal axes.
    #[must_use]
    pub fn clamp_to_bound(&self, x: f64, z: f64) -> (f64, f64) {
        // Unlike `f64::clamp`, an inverted range does not panic.
        let clamp = |value: f64, min: f64, max: f64| if value < min { min } else { value.min(max) };
        let half = self.new_diameter / 2.0;
        let margin = f64::from(1.0E-5f32);
        (
            clamp(x, self.center_x - half, self.center_x + half - margin),
            clamp(z, self.center_z - half, self.center_z + half - margin),
        )
    }
}

/// A requested change to a world border. Apply it with [`World::change_border`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BorderChange {
    /// Move the centre of the border.
    Center { x: f64, z: f64 },
    /// Resize the border. `lerp_millis` of `None` resizes it instantly.
    Size {
        diameter: f64,
        lerp_millis: Option<i64>,
    },
    /// Set the warning distance in blocks.
    WarningDistance(i32),
    /// Set the warning time in ticks.
    WarningTime(i32),
    /// Set the damage buffer in blocks.
    DamageBuffer(f32),
    /// Set the damage per block.
    DamageAmount(f32),
    /// Reset the whole border to its defaults.
    Reset,
}

impl World {
    /// Changes this world's border, the only way to do so.
    ///
    /// Fires a cancellable [`WorldBorderChangeEvent`] first and applies the
    /// (possibly handler edited) result. The border lock is not held while
    /// handlers run, so they can read the border or call back into the world.
    ///
    /// Returns `false` if a handler cancelled the change, in which case the
    /// border is untouched.
    pub fn change_border(self: &Arc<Self>, change: BorderChange) -> bool {
        let old_settings = self
            .worldborder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .settings();
        let mut new_settings = old_settings;
        let mut lerp_millis = None;
        let change_type = match change {
            BorderChange::Center { x, z } => {
                new_settings.center_x = x;
                new_settings.center_z = z;
                WorldBorderChangeType::Center
            }
            BorderChange::Size {
                diameter,
                lerp_millis: lerp,
            } => {
                new_settings.diameter = diameter;
                lerp_millis = lerp;
                WorldBorderChangeType::Size
            }
            BorderChange::WarningDistance(distance) => {
                new_settings.warning_distance = distance;
                WorldBorderChangeType::WarningDistance
            }
            BorderChange::WarningTime(ticks) => {
                new_settings.warning_time = ticks;
                WorldBorderChangeType::WarningTime
            }
            BorderChange::DamageBuffer(buffer) => {
                new_settings.damage_buffer = buffer;
                WorldBorderChangeType::DamageBuffer
            }
            BorderChange::DamageAmount(amount) => {
                new_settings.damage_amount = amount;
                WorldBorderChangeType::DamageAmount
            }
            BorderChange::Reset => {
                new_settings = WorldBorderSettings::DEFAULT;
                WorldBorderChangeType::Reset
            }
        };

        let mut event = WorldBorderChangeEvent {
            world: self.clone(),
            change_type,
            old_settings,
            new_settings,
            lerp_millis,
            cancelled: false,
        };
        if let Some(server) = self.server.upgrade() {
            server.plugin_manager.fire_blocking(&server, &mut event);
        }
        if event.cancelled {
            return false;
        }

        // Apply by the type we built, not `event.change_type`: a handler only
        // gets to change the values, not which setting is being changed.
        let new = event.new_settings;
        let mut border = self
            .worldborder
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match change_type {
            WorldBorderChangeType::Center => border.set_center(self, new.center_x, new.center_z),
            WorldBorderChangeType::Size => {
                border.set_diameter(self, new.diameter, event.lerp_millis);
            }
            WorldBorderChangeType::WarningDistance => {
                border.set_warning_distance(self, new.warning_distance);
            }
            WorldBorderChangeType::WarningTime => border.set_warning_delay(self, new.warning_time),
            WorldBorderChangeType::DamageBuffer => border.set_damage_buffer(new.damage_buffer),
            WorldBorderChangeType::DamageAmount => border.set_damage_per_block(new.damage_amount),
            WorldBorderChangeType::Reset => border.reset(self, &new),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Worldborder;

    fn centered_border(diameter: f64) -> Worldborder {
        Worldborder::new(0.0, 0.0, diameter, 0, 5, 300)
    }

    /// `find_safe_location` only falls through to the `clamp_block` fallback
    /// because a zero-width border rejects every candidate it scans: `contains`
    /// reduces to `x >= center && x < center`, which no coordinate satisfies.
    #[test]
    fn a_zero_width_border_contains_no_block() {
        let border = centered_border(0.0);

        assert!(!border.contains_block(0, 0));
        assert!(
            (-32..=32).all(|x| (-32..=32).all(|z| !border.contains_block(x, z))),
            "a zero-width border should contain no block in the portal search area"
        );
    }

    /// `/worldborder set 0` is accepted, because the command's consumer is
    /// `BoundedNumArgumentConsumer::new().min(0.0)` and that bound is inclusive.
    #[test]
    fn clamp_block_handles_a_zero_width_border() {
        let border = centered_border(0.0);

        assert_eq!(border.clamp_block(0, 0), (0, 0));
        assert_eq!(border.clamp_block(100, -100), (0, 0));
    }

    /// A centre off the block grid puts both edges inside the same block, so the
    /// border spans no block boundary even though its diameter is not zero.
    #[test]
    fn clamp_block_handles_a_border_narrower_than_one_block() {
        let border = Worldborder::new(0.5, 0.5, 0.5, 0, 5, 300);

        assert_eq!(border.clamp_block(100, -100), (0, 0));
    }

    #[test]
    fn clamp_block_still_clamps_a_normal_border() {
        let border = centered_border(10.0);

        assert_eq!(border.clamp_block(100, 100), (4, 4));
        assert_eq!(border.clamp_block(-100, -100), (-5, -5));
        assert_eq!(border.clamp_block(2, -3), (2, -3));
    }
}
