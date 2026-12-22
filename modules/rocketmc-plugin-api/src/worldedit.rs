//! WorldEdit-lite helpers: fill, hollow boxes, walls and pattern fills over a [`Cuboid`].
//!
//! Every function refuses regions larger than `max_blocks` so a typo cannot freeze the
//! server tick.
//!
//! ```rust,ignore
//! let area = Cuboid::new(BlockVec::new(0, 60, 0), BlockVec::new(9, 64, 9));
//! worldedit::fill(&world, &area, "minecraft:stone", 100_000)?;
//! worldedit::walls(&world, &area, "minecraft:glass", 100_000)?;
//! ```

use crate::{
    World,
    geometry::{BlockVec, Cuboid},
    wit::rocketmc::plugin::world::{BlockFlags, BlockPos},
};

fn check(area: &Cuboid, max_blocks: u64) -> Result<(), String> {
    let volume = area.volume();
    if volume > max_blocks {
        Err(format!(
            "region too large: {volume} blocks (limit {max_blocks})"
        ))
    } else {
        Ok(())
    }
}

fn put(world: &World, pos: BlockVec, block: &str) -> bool {
    wit_bindgen::block_on(world.set_block_by_name(
        BlockPos {
            x: pos.x,
            y: pos.y,
            z: pos.z,
        },
        block.to_owned(),
        BlockFlags::NOTIFY_LISTENERS | BlockFlags::NOTIFY_NEIGHBORS,
    ))
}

/// Whether `pos` lies on the outer shell of `area`.
#[must_use]
pub fn is_surface(area: &Cuboid, pos: BlockVec) -> bool {
    pos.x == area.min.x
        || pos.x == area.max.x
        || pos.y == area.min.y
        || pos.y == area.max.y
        || pos.z == area.min.z
        || pos.z == area.max.z
}

/// Whether `pos` lies on the four vertical sides of `area` (no floor/ceiling).
#[must_use]
pub fn is_wall(area: &Cuboid, pos: BlockVec) -> bool {
    pos.x == area.min.x || pos.x == area.max.x || pos.z == area.min.z || pos.z == area.max.z
}

/// Fills the whole region; returns the number of blocks changed.
///
/// # Errors
/// If the region exceeds `max_blocks`.
pub fn fill(world: &World, area: &Cuboid, block: &str, max_blocks: u64) -> Result<u64, String> {
    fill_with(world, area, max_blocks, |_| Some(block.to_string()))
}

/// Fills only the outer shell (floor, ceiling and walls).
///
/// # Errors
/// If the region exceeds `max_blocks`.
pub fn hollow(world: &World, area: &Cuboid, block: &str, max_blocks: u64) -> Result<u64, String> {
    fill_with(world, area, max_blocks, |p| {
        is_surface(area, p).then(|| block.to_string())
    })
}

/// Fills only the four vertical walls.
///
/// # Errors
/// If the region exceeds `max_blocks`.
pub fn walls(world: &World, area: &Cuboid, block: &str, max_blocks: u64) -> Result<u64, String> {
    fill_with(world, area, max_blocks, |p| {
        is_wall(area, p).then(|| block.to_string())
    })
}

/// Fills using a per-position chooser; `None` leaves the block untouched. Returns the
/// number of blocks the world accepted.
///
/// # Errors
/// If the region exceeds `max_blocks`.
pub fn fill_with<F>(
    world: &World,
    area: &Cuboid,
    max_blocks: u64,
    mut choose: F,
) -> Result<u64, String>
where
    F: FnMut(BlockVec) -> Option<String>,
{
    check(area, max_blocks)?;
    let mut changed = 0;
    for pos in area.iter() {
        if let Some(block) = choose(pos) {
            if put(world, pos, &block) {
                changed += 1;
            }
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_and_wall_predicates() {
        let a = Cuboid::new(BlockVec::new(0, 0, 0), BlockVec::new(4, 4, 4));
        assert!(is_surface(&a, BlockVec::new(2, 0, 2)));
        assert!(!is_wall(&a, BlockVec::new(2, 0, 2)));
        assert!(is_wall(&a, BlockVec::new(0, 2, 2)));
        assert!(!is_surface(&a, BlockVec::new(2, 2, 2)));
        assert!(check(&a, 124).is_err());
        assert!(check(&a, 125).is_ok());
    }
}
