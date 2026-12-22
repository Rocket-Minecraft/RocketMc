//! Bukkit-style geometry helpers: [`Vec3`], [`BlockVec`], [`BoundingBox`] and [`Cuboid`].
//!
//! Pure Rust, no host calls. Angles are in degrees and follow Minecraft's
//! convention (yaw 0 = +Z / south, yaw 90 = -X / west, pitch -90 = straight up).
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::geometry::{BoundingBox, Vec3};
//!
//! let look = Vec3::from_yaw_pitch(90.0, 0.0);
//! let area = BoundingBox::centered(Vec3::new(0.0, 64.0, 0.0), 10.0, 4.0, 10.0);
//! assert!(area.contains(Vec3::new(1.0, 65.0, 1.0)));
//! ```

use std::ops::{Add, Mul, Neg, Sub};

/// A 3D vector of `f64` (Bukkit `Vector`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec3 {
    /// X component.
    pub x: f64,
    /// Y component.
    pub y: f64,
    /// Z component.
    pub z: f64,
}

impl Vec3 {
    /// The zero vector.
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);

    /// Creates a vector.
    #[must_use]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    /// Dot product.
    #[must_use]
    pub fn dot(self, o: Self) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    /// Cross product.
    #[must_use]
    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    /// Squared length.
    #[must_use]
    pub fn length_squared(self) -> f64 {
        self.dot(self)
    }

    /// Length.
    #[must_use]
    pub fn length(self) -> f64 {
        self.length_squared().sqrt()
    }

    /// Squared distance to `o`.
    #[must_use]
    pub fn distance_squared(self, o: Self) -> f64 {
        (self - o).length_squared()
    }

    /// Distance to `o`.
    #[must_use]
    pub fn distance(self, o: Self) -> f64 {
        (self - o).length()
    }

    /// Unit vector in the same direction, or [`Vec3::ZERO`] for a zero vector.
    #[must_use]
    pub fn normalized(self) -> Self {
        let len = self.length();
        if len == 0.0 {
            Self::ZERO
        } else {
            self * (1.0 / len)
        }
    }

    /// Linear interpolation: `t = 0` gives `self`, `t = 1` gives `o`.
    #[must_use]
    pub fn lerp(self, o: Self, t: f64) -> Self {
        self + (o - self) * t
    }

    /// Midpoint between `self` and `o`.
    #[must_use]
    pub fn midpoint(self, o: Self) -> Self {
        self.lerp(o, 0.5)
    }

    /// Angle between two vectors in radians (0 if either is zero).
    #[must_use]
    pub fn angle(self, o: Self) -> f64 {
        let d = self.length() * o.length();
        if d == 0.0 {
            return 0.0;
        }
        (self.dot(o) / d).clamp(-1.0, 1.0).acos()
    }

    /// Block coordinates containing this point.
    #[must_use]
    pub fn to_block(self) -> BlockVec {
        BlockVec::new(
            self.x.floor() as i32,
            self.y.floor() as i32,
            self.z.floor() as i32,
        )
    }

    /// Direction vector for a Minecraft yaw/pitch pair (degrees).
    #[must_use]
    pub fn from_yaw_pitch(yaw: f32, pitch: f32) -> Self {
        let yaw = f64::from(yaw).to_radians();
        let pitch = f64::from(pitch).to_radians();
        let xz = pitch.cos();
        Self::new(-xz * yaw.sin(), -pitch.sin(), xz * yaw.cos())
    }

    /// Yaw and pitch (degrees) of this direction. Yaw is in `(-180, 180]`.
    #[must_use]
    pub fn to_yaw_pitch(self) -> (f32, f32) {
        let yaw = (-self.x).atan2(self.z).to_degrees();
        let pitch = (-self.y).atan2(self.x.hypot(self.z)).to_degrees();
        (yaw as f32, pitch as f32)
    }
}

impl Add for Vec3 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Vec3 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f64> for Vec3 {
    type Output = Self;
    fn mul(self, k: f64) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }
}

impl Neg for Vec3 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

/// Integer block coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct BlockVec {
    /// X coordinate.
    pub x: i32,
    /// Y coordinate.
    pub y: i32,
    /// Z coordinate.
    pub z: i32,
}

impl BlockVec {
    /// Creates block coordinates.
    #[must_use]
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// Returns these coordinates moved by `(dx, dy, dz)`.
    #[must_use]
    pub const fn offset(self, dx: i32, dy: i32, dz: i32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.z + dz)
    }

    /// Chunk coordinates `(x, z)` containing this block.
    #[must_use]
    pub const fn chunk(self) -> (i32, i32) {
        (self.x >> 4, self.z >> 4)
    }

    /// Centre of the block as a point.
    #[must_use]
    pub fn center(self) -> Vec3 {
        Vec3::new(
            f64::from(self.x) + 0.5,
            f64::from(self.y) + 0.5,
            f64::from(self.z) + 0.5,
        )
    }

    /// Squared distance between block centres.
    #[must_use]
    pub fn distance_squared(self, o: Self) -> f64 {
        self.center().distance_squared(o.center())
    }

    /// The six face-adjacent neighbours.
    #[must_use]
    pub const fn neighbors(self) -> [Self; 6] {
        [
            self.offset(1, 0, 0),
            self.offset(-1, 0, 0),
            self.offset(0, 1, 0),
            self.offset(0, -1, 0),
            self.offset(0, 0, 1),
            self.offset(0, 0, -1),
        ]
    }
}

/// An axis-aligned box (Bukkit `BoundingBox`). `min` is inclusive, `max` exclusive for
/// [`BoundingBox::contains`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingBox {
    /// Lowest corner.
    pub min: Vec3,
    /// Highest corner.
    pub max: Vec3,
}

impl BoundingBox {
    /// Builds a box from two opposite corners in any order.
    #[must_use]
    pub fn from_corners(a: Vec3, b: Vec3) -> Self {
        Self {
            min: Vec3::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            max: Vec3::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        }
    }

    /// The unit box of one block.
    #[must_use]
    pub fn of_block(b: BlockVec) -> Self {
        let min = Vec3::new(f64::from(b.x), f64::from(b.y), f64::from(b.z));
        Self {
            min,
            max: min + Vec3::new(1.0, 1.0, 1.0),
        }
    }

    /// A box centred on `center` with full side lengths `sx`, `sy`, `sz`.
    #[must_use]
    pub fn centered(center: Vec3, sx: f64, sy: f64, sz: f64) -> Self {
        let h = Vec3::new(sx.abs() / 2.0, sy.abs() / 2.0, sz.abs() / 2.0);
        Self {
            min: center - h,
            max: center + h,
        }
    }

    /// Centre point.
    #[must_use]
    pub fn center(&self) -> Vec3 {
        self.min.midpoint(self.max)
    }

    /// Volume.
    #[must_use]
    pub fn volume(&self) -> f64 {
        let d = self.max - self.min;
        d.x * d.y * d.z
    }

    /// Whether `p` lies inside (`min` inclusive, `max` exclusive).
    #[must_use]
    pub fn contains(&self, p: Vec3) -> bool {
        p.x >= self.min.x
            && p.x < self.max.x
            && p.y >= self.min.y
            && p.y < self.max.y
            && p.z >= self.min.z
            && p.z < self.max.z
    }

    /// Whether the two boxes overlap (touching faces do not count).
    #[must_use]
    pub fn overlaps(&self, o: &Self) -> bool {
        self.min.x < o.max.x
            && self.max.x > o.min.x
            && self.min.y < o.max.y
            && self.max.y > o.min.y
            && self.min.z < o.max.z
            && self.max.z > o.min.z
    }

    /// The overlapping region, if any.
    #[must_use]
    pub fn intersection(&self, o: &Self) -> Option<Self> {
        self.overlaps(o).then(|| Self {
            min: Vec3::new(
                self.min.x.max(o.min.x),
                self.min.y.max(o.min.y),
                self.min.z.max(o.min.z),
            ),
            max: Vec3::new(
                self.max.x.min(o.max.x),
                self.max.y.min(o.max.y),
                self.max.z.min(o.max.z),
            ),
        })
    }

    /// Grows the box by `amount` on every side (negative shrinks).
    #[must_use]
    pub fn expand(&self, amount: f64) -> Self {
        let d = Vec3::new(amount, amount, amount);
        Self {
            min: self.min - d,
            max: self.max + d,
        }
    }

    /// Moves the box by `delta`.
    #[must_use]
    pub fn shift(&self, delta: Vec3) -> Self {
        Self {
            min: self.min + delta,
            max: self.max + delta,
        }
    }

    /// Distance along a ray to where it first enters the box, within `max_distance`.
    /// Returns `Some(0.0)` when the origin is already inside. `direction` need not be unit length
    /// but must be non-zero.
    #[must_use]
    pub fn ray_trace(&self, origin: Vec3, direction: Vec3, max_distance: f64) -> Option<f64> {
        let dir = direction.normalized();
        if dir == Vec3::ZERO {
            return None;
        }
        let (mut t_min, mut t_max) = (0.0_f64, max_distance);
        let axes = [
            (origin.x, dir.x, self.min.x, self.max.x),
            (origin.y, dir.y, self.min.y, self.max.y),
            (origin.z, dir.z, self.min.z, self.max.z),
        ];
        for (o, d, lo, hi) in axes {
            if d.abs() < 1e-12 {
                if o < lo || o > hi {
                    return None;
                }
            } else {
                let (a, b) = ((lo - o) / d, (hi - o) / d);
                t_min = t_min.max(a.min(b));
                t_max = t_max.min(a.max(b));
                if t_min > t_max {
                    return None;
                }
            }
        }
        Some(t_min)
    }
}

/// An inclusive block region, useful for protection/claim plugins (WorldEdit-style selection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Cuboid {
    /// Lowest corner (inclusive).
    pub min: BlockVec,
    /// Highest corner (inclusive).
    pub max: BlockVec,
}

impl Cuboid {
    /// Builds a region from two opposite corners in any order.
    #[must_use]
    pub fn new(a: BlockVec, b: BlockVec) -> Self {
        Self {
            min: BlockVec::new(a.x.min(b.x), a.y.min(b.y), a.z.min(b.z)),
            max: BlockVec::new(a.x.max(b.x), a.y.max(b.y), a.z.max(b.z)),
        }
    }

    /// Whether the block is inside the region.
    #[must_use]
    pub const fn contains(&self, b: BlockVec) -> bool {
        b.x >= self.min.x
            && b.x <= self.max.x
            && b.y >= self.min.y
            && b.y <= self.max.y
            && b.z >= self.min.z
            && b.z <= self.max.z
    }

    /// Number of blocks in the region.
    #[must_use]
    pub fn volume(&self) -> u64 {
        let w = |lo: i32, hi: i32| (i64::from(hi) - i64::from(lo) + 1) as u64;
        w(self.min.x, self.max.x) * w(self.min.y, self.max.y) * w(self.min.z, self.max.z)
    }

    /// Whether two regions share at least one block.
    #[must_use]
    pub const fn overlaps(&self, o: &Self) -> bool {
        self.min.x <= o.max.x
            && self.max.x >= o.min.x
            && self.min.y <= o.max.y
            && self.max.y >= o.min.y
            && self.min.z <= o.max.z
            && self.max.z >= o.min.z
    }

    /// Grows the region by `amount` blocks on every side.
    #[must_use]
    pub const fn expand(&self, amount: i32) -> Self {
        Self {
            min: self.min.offset(-amount, -amount, -amount),
            max: self.max.offset(amount, amount, amount),
        }
    }

    /// Iterates every block (x outermost, z innermost).
    pub fn iter(&self) -> impl Iterator<Item = BlockVec> + use<> {
        let (min, max) = (self.min, self.max);
        (min.x..=max.x).flat_map(move |x| {
            (min.y..=max.y).flat_map(move |y| (min.z..=max.z).map(move |z| BlockVec::new(x, y, z)))
        })
    }
}

/// Iterates every block within `radius` of `center` (a filled sphere, x outermost).
pub fn sphere(center: BlockVec, radius: i32) -> impl Iterator<Item = BlockVec> + use<> {
    let r = radius.max(0);
    let r2 = i64::from(r) * i64::from(r);
    (-r..=r).flat_map(move |dx| {
        (-r..=r).flat_map(move |dy| {
            (-r..=r).filter_map(move |dz| {
                let d2 = i64::from(dx).pow(2) + i64::from(dy).pow(2) + i64::from(dz).pow(2);
                (d2 <= r2).then(|| center.offset(dx, dy, dz))
            })
        })
    })
}

/// Iterates the blocks of a flat filled circle on the horizontal plane at `center.y`.
pub fn circle_xz(center: BlockVec, radius: i32) -> impl Iterator<Item = BlockVec> + use<> {
    let r = radius.max(0);
    let r2 = i64::from(r) * i64::from(r);
    (-r..=r).flat_map(move |dx| {
        (-r..=r).filter_map(move |dz| {
            let d2 = i64::from(dx).pow(2) + i64::from(dz).pow(2);
            (d2 <= r2).then(|| center.offset(dx, 0, dz))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaw_pitch_round_trip() {
        let v = Vec3::from_yaw_pitch(90.0, 0.0);
        assert!((v.x + 1.0).abs() < 1e-9 && v.z.abs() < 1e-9);
        let (yaw, pitch) = v.to_yaw_pitch();
        assert!((yaw - 90.0).abs() < 1e-3 && pitch.abs() < 1e-3);
    }

    #[test]
    fn box_contains_and_ray() {
        let b = BoundingBox::of_block(BlockVec::new(0, 0, 0));
        assert!(b.contains(Vec3::new(0.5, 0.5, 0.5)));
        assert!(!b.contains(Vec3::new(1.0, 0.5, 0.5)));
        let d = b.ray_trace(Vec3::new(-2.0, 0.5, 0.5), Vec3::new(1.0, 0.0, 0.0), 10.0);
        assert!(d.is_some_and(|d| (d - 2.0).abs() < 1e-9));
    }

    #[test]
    fn sphere_and_circle() {
        let c = BlockVec::new(0, 0, 0);
        assert_eq!(sphere(c, 0).count(), 1);
        assert_eq!(sphere(c, 1).count(), 7);
        assert_eq!(circle_xz(c, 1).count(), 5);
    }

    #[test]
    fn cuboid_iter_matches_volume() {
        let c = Cuboid::new(BlockVec::new(2, 0, 0), BlockVec::new(0, 1, 2));
        assert_eq!(c.iter().count() as u64, c.volume());
        assert_eq!(c.volume(), 18);
    }
}
