//! Particle shape generators (circle, sphere, line, helix) and drawing helpers.
//!
//! The generators are pure functions that return points; [`draw`] and
//! [`draw_for`] spawn a particle at each point.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::{shapes::{self, Plane}, geometry::Vec3, particles::Particle};
//!
//! let ring = shapes::circle(Vec3::new(0.5, 65.0, 0.5), 2.0, 40, Plane::Xz);
//! shapes::draw(&world, Particle::Flame, &ring);
//! ```

use crate::{Player, World, geometry::Vec3, particles::Particle};
use std::f64::consts::PI;

/// Plane in which a circle is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plane {
    /// Horizontal (flat on the ground).
    Xz,
    /// Vertical, facing east/west.
    Xy,
    /// Vertical, facing north/south.
    Yz,
}

/// `points` evenly spaced points on a circle.
#[must_use]
pub fn circle(center: Vec3, radius: f64, points: usize, plane: Plane) -> Vec<Vec3> {
    (0..points)
        .map(|i| {
            let a = 2.0 * PI * i as f64 / points.max(1) as f64;
            let (c, s) = (a.cos() * radius, a.sin() * radius);
            match plane {
                Plane::Xz => Vec3::new(center.x + c, center.y, center.z + s),
                Plane::Xy => Vec3::new(center.x + c, center.y + s, center.z),
                Plane::Yz => Vec3::new(center.x, center.y + c, center.z + s),
            }
        })
        .collect()
}

/// `points` roughly evenly distributed points on a sphere surface (Fibonacci lattice).
#[must_use]
pub fn sphere(center: Vec3, radius: f64, points: usize) -> Vec<Vec3> {
    let golden = PI * (3.0 - 5.0_f64.sqrt());
    (0..points)
        .map(|i| {
            let y = if points <= 1 {
                0.0
            } else {
                1.0 - 2.0 * i as f64 / (points - 1) as f64
            };
            let r = (1.0 - y * y).max(0.0).sqrt();
            let theta = golden * i as f64;
            Vec3::new(
                center.x + radius * r * theta.cos(),
                center.y + radius * y,
                center.z + radius * r * theta.sin(),
            )
        })
        .collect()
}

/// Points along the segment `a`→`b`, `spacing` blocks apart (both ends included).
#[must_use]
pub fn line(a: Vec3, b: Vec3, spacing: f64) -> Vec<Vec3> {
    let length = a.distance(b);
    if length <= f64::EPSILON || spacing <= 0.0 {
        return vec![a];
    }
    let steps = (length / spacing).floor() as usize;
    let mut out: Vec<Vec3> = (0..=steps)
        .map(|i| a.lerp(b, (i as f64 * spacing / length).min(1.0)))
        .collect();
    if out.last().is_some_and(|last| last.distance(b) > 1e-9) {
        out.push(b);
    }
    out
}

/// A rising spiral around a vertical axis through `base`.
#[must_use]
pub fn helix(base: Vec3, radius: f64, height: f64, turns: f64, points: usize) -> Vec<Vec3> {
    (0..points)
        .map(|i| {
            let t = if points <= 1 {
                0.0
            } else {
                i as f64 / (points - 1) as f64
            };
            let a = 2.0 * PI * turns * t;
            Vec3::new(
                base.x + radius * a.cos(),
                base.y + height * t,
                base.z + radius * a.sin(),
            )
        })
        .collect()
}

/// Spawns one particle at every point, visible to everyone nearby.
pub fn draw(world: &World, particle: Particle, points: &[Vec3]) {
    for p in points {
        world.spawn_particle(particle, (p.x, p.y, p.z), (0.0, 0.0, 0.0), 0.0, 1);
    }
}

/// Spawns one particle at every point for a single player only.
pub fn draw_for(player: &Player, particle: Particle, points: &[Vec3]) {
    for p in points {
        player.spawn_particles(particle, (p.x, p.y, p.z), 1, (0.0, 0.0, 0.0), 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_points_lie_on_radius() {
        let c = Vec3::new(1.0, 2.0, 3.0);
        for plane in [Plane::Xz, Plane::Xy, Plane::Yz] {
            let pts = circle(c, 2.5, 16, plane);
            assert_eq!(pts.len(), 16);
            assert!(pts.iter().all(|p| (p.distance(c) - 2.5).abs() < 1e-9));
        }
    }

    #[test]
    fn sphere_points_lie_on_radius() {
        let c = Vec3::new(0.0, 64.0, 0.0);
        let pts = sphere(c, 3.0, 50);
        assert_eq!(pts.len(), 50);
        assert!(pts.iter().all(|p| (p.distance(c) - 3.0).abs() < 1e-9));
    }

    #[test]
    fn line_includes_both_ends() {
        let a = Vec3::new(0.0, 0.0, 0.0);
        let b = Vec3::new(10.0, 0.0, 0.0);
        let pts = line(a, b, 0.5);
        assert_eq!(pts.first().copied(), Some(a));
        assert!(pts.last().unwrap().distance(b) < 1e-9);
        assert_eq!(pts.len(), 21);
        assert_eq!(line(a, a, 1.0), vec![a]);
    }

    #[test]
    fn helix_climbs() {
        let pts = helix(Vec3::new(0.0, 0.0, 0.0), 1.0, 4.0, 2.0, 30);
        assert_eq!(pts.len(), 30);
        assert!((pts[29].y - 4.0).abs() < 1e-9);
        assert!(pts.windows(2).all(|w| w[1].y >= w[0].y));
    }
}
