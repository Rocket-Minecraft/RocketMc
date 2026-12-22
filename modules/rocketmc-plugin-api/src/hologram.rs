//! Floating-text holograms built from text display entities.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::{hologram::Hologram, geometry::Vec3};
//!
//! let holo = Hologram::spawn(world, Vec3::new(0.5, 66.0, 0.5), &["&6&lWelcome", "&7to the server"]);
//! holo.set_lines(&["&6&lWelcome", "&7online: 12"]);
//! holo.remove(); // consumes the hologram
//! ```
//!
//! Lines are listed top to bottom. The hologram is not persisted by the
//! server: respawn it in `on_load` and call [`Hologram::remove`] in `on_unload`.

use crate::{
    Entity, EntityType, World,
    display::{BillboardMode, EntityDisplayExt},
    geometry::Vec3,
    messages::colorize,
};

/// Vertical distance between two lines, in blocks.
pub const LINE_SPACING: f64 = 0.28;

/// A multi-line floating text made of one text display entity per line.
pub struct Hologram {
    world: World,
    origin: Vec3,
    lines: Vec<Entity>,
}

/// World-space position of the line at `index` for a hologram whose first
/// (top) line is at `origin`.
#[must_use]
pub fn line_position(origin: Vec3, index: usize) -> Vec3 {
    Vec3::new(origin.x, origin.y - LINE_SPACING * index as f64, origin.z)
}

impl Hologram {
    /// Spawns a hologram (taking ownership of the world handle) with its top line at `origin` (`&` colour codes allowed).
    #[must_use]
    pub fn spawn(world: World, origin: Vec3, lines: &[&str]) -> Self {
        let mut hologram = Self {
            world,
            origin,
            lines: Vec::new(),
        };
        hologram.set_lines(lines);
        hologram
    }

    /// Replaces the text. Existing line entities are reused; extra ones are
    /// removed and missing ones are spawned.
    pub fn set_lines(&mut self, lines: &[&str]) {
        while self.lines.len() > lines.len() {
            if let Some(entity) = self.lines.pop() {
                entity.remove();
            }
        }
        for (index, text) in lines.iter().enumerate() {
            if index >= self.lines.len() {
                let p = line_position(self.origin, index);
                let entity = wit_bindgen::block_on(
                    self.world
                        .spawn_entity(EntityType::TextDisplay, (p.x, p.y, p.z)),
                );
                if let Some(display) = entity.as_text_display() {
                    display.get_display().set_billboard(BillboardMode::Center);
                }
                self.lines.push(entity);
            }
            if let Some(display) = self.lines[index].as_text_display() {
                display.set_text(colorize(text));
            }
        }
    }

    /// Number of lines.
    #[must_use]
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// Returns `true` if the hologram has no lines.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Removes every line entity.
    pub fn remove(self) {
        for entity in self.lines {
            entity.remove();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_stack_downwards() {
        let origin = Vec3::new(1.0, 70.0, 2.0);
        assert_eq!(line_position(origin, 0), origin);
        let third = line_position(origin, 2);
        assert!((third.y - (70.0 - 2.0 * LINE_SPACING)).abs() < 1e-9);
        assert_eq!((third.x, third.z), (1.0, 2.0));
    }
}
