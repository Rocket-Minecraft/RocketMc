use crate::world::World;
use rocketmc_macros::{Event, cancellable};
use rocketmc_world::chunk::ChunkData;
use std::sync::Arc;

/// An event that occurs when a chunk is loaded in a world.
///
/// This event contains information about the world and the chunk being loaded.
///
/// The chunk is already published and fully loaded when this fires, so cancelling has no effect (as in Bukkit, where the event is not cancellable).
#[cancellable]
#[derive(Event, Clone)]
pub struct ChunkLoad {
    /// The world in which the chunk is being loaded.
    pub world: Arc<World>,

    /// The chunk data being loaded.
    pub chunk: Arc<ChunkData>,
}

impl ChunkLoad {
    #[must_use]
    pub const fn new(world: Arc<World>, chunk: Arc<ChunkData>) -> Self {
        Self {
            world,
            chunk,
            cancelled: false,
        }
    }
}
