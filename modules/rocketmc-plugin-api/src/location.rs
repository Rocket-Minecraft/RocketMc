//! A Bukkit-style [`Location`]: world name, position and rotation in one value.
//!
//! Locations convert to and from a compact `world;x;y;z;yaw;pitch` string so they can be
//! stored in plugin config files.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::location::Location;
//!
//! let spawn = Location::new("world", 0.5, 64.0, 0.5).with_rotation(90.0, 0.0);
//! let saved = spawn.to_string();
//! let loaded: Location = saved.parse().unwrap_or(spawn);
//! ```

use crate::geometry::{BlockVec, Vec3};
use std::{fmt, str::FromStr};

/// A position and rotation inside a named world.
#[derive(Debug, Clone, PartialEq)]
pub struct Location {
    /// World name.
    pub world: String,
    /// Position.
    pub pos: Vec3,
    /// Yaw in degrees.
    pub yaw: f32,
    /// Pitch in degrees.
    pub pitch: f32,
}

impl Location {
    /// Creates a location with zero rotation.
    #[must_use]
    pub fn new(world: impl Into<String>, x: f64, y: f64, z: f64) -> Self {
        Self {
            world: world.into(),
            pos: Vec3::new(x, y, z),
            yaw: 0.0,
            pitch: 0.0,
        }
    }

    /// Returns a copy with the given rotation.
    #[must_use]
    pub fn with_rotation(mut self, yaw: f32, pitch: f32) -> Self {
        self.yaw = yaw;
        self.pitch = pitch;
        self
    }

    /// Block containing this location.
    #[must_use]
    pub fn block(&self) -> BlockVec {
        self.pos.to_block()
    }

    /// Chunk coordinates `(x, z)` containing this location.
    #[must_use]
    pub fn chunk(&self) -> (i32, i32) {
        self.block().chunk()
    }

    /// Unit vector this location faces.
    #[must_use]
    pub fn direction(&self) -> Vec3 {
        Vec3::from_yaw_pitch(self.yaw, self.pitch)
    }

    /// Returns a copy moved by `(dx, dy, dz)`.
    #[must_use]
    pub fn add(&self, dx: f64, dy: f64, dz: f64) -> Self {
        Self {
            pos: self.pos + Vec3::new(dx, dy, dz),
            ..self.clone()
        }
    }

    /// Returns a copy moved `distance` blocks along its facing direction.
    #[must_use]
    pub fn forward(&self, distance: f64) -> Self {
        Self {
            pos: self.pos + self.direction() * distance,
            ..self.clone()
        }
    }

    /// Returns a copy snapped to the centre of its block (x/z centred, y at the block floor).
    #[must_use]
    pub fn block_center(&self) -> Self {
        let b = self.block();
        Self {
            pos: Vec3::new(f64::from(b.x) + 0.5, f64::from(b.y), f64::from(b.z) + 0.5),
            ..self.clone()
        }
    }

    /// Returns a copy rotated to look at `target`.
    #[must_use]
    pub fn looking_at(&self, target: Vec3) -> Self {
        let (yaw, pitch) = (target - self.pos).to_yaw_pitch();
        Self {
            yaw,
            pitch,
            ..self.clone()
        }
    }

    /// Whether both locations are in the same world.
    #[must_use]
    pub fn same_world(&self, other: &Self) -> bool {
        self.world == other.world
    }

    /// Distance to `other`, or `None` when the worlds differ.
    #[must_use]
    pub fn distance(&self, other: &Self) -> Option<f64> {
        self.same_world(other).then(|| self.pos.distance(other.pos))
    }

    /// Squared distance to `other`, or `None` when the worlds differ.
    #[must_use]
    pub fn distance_squared(&self, other: &Self) -> Option<f64> {
        self.same_world(other)
            .then(|| self.pos.distance_squared(other.pos))
    }
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{};{};{};{};{};{}",
            self.world, self.pos.x, self.pos.y, self.pos.z, self.yaw, self.pitch
        )
    }
}

impl FromStr for Location {
    type Err = String;

    /// Parses `world;x;y;z` or `world;x;y;z;yaw;pitch`.
    fn from_str(s: &str) -> Result<Self, String> {
        let parts: Vec<&str> = s.split(';').collect();
        if parts.len() != 4 && parts.len() != 6 {
            return Err(format!("expected 'world;x;y;z[;yaw;pitch]', got '{s}'"));
        }
        if parts[0].is_empty() {
            return Err("world name is empty".to_string());
        }
        let num = |i: usize| -> Result<f64, String> {
            parts[i]
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("invalid number '{}'", parts[i]))
        };
        let mut loc = Self::new(parts[0], num(1)?, num(2)?, num(3)?);
        if parts.len() == 6 {
            loc.yaw = num(4)? as f32;
            loc.pitch = num(5)? as f32;
        }
        Ok(loc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_round_trip() {
        let a = Location::new("world_nether", 1.5, 70.0, -3.25).with_rotation(90.0, -10.0);
        let b: Location = a.to_string().parse().unwrap();
        assert_eq!(a, b);
        assert!("world;1;2".parse::<Location>().is_err());
        assert!("world;a;2;3".parse::<Location>().is_err());
    }

    #[test]
    fn distance_requires_same_world() {
        let a = Location::new("a", 0.0, 0.0, 0.0);
        let b = Location::new("a", 3.0, 4.0, 0.0);
        assert_eq!(a.distance(&b), Some(5.0));
        assert_eq!(a.distance(&Location::new("b", 0.0, 0.0, 0.0)), None);
    }
}
