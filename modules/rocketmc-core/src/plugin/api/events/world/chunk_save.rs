use crate::world::World;
use rocketmc_macros::{Event, cancellable};
use rocketmc_world::chunk::ChunkData;
use std::sync::Arc;

/// An event that occurs when a chunk is saved in a world.
///
/// This event contains information about the world and the chunk being saved.
///
/// The chunk has already been handed to the writer when this fires, so cancelling has no effect. Skipping the write would lose data for chunks that are being unloaded.
#[cancellable]
#[derive(Event, Clone)]
pub struct ChunkSave {
    /// The world in which the chunk is being saved.
    pub world: Arc<World>,

    /// The chunk data being saved.
    pub chunk: Arc<ChunkData>,
}

impl ChunkSave {
    #[must_use]
    pub const fn new(world: Arc<World>, chunk: Arc<ChunkData>) -> Self {
        Self {
            world,
            chunk,
            cancelled: false,
        }
    }
}
