use super::BlockEntity;
use crate::block::blocks::sculk::sculk_shrieker::SculkShriekerBlock;
use crate::world::World;
use crate::world::vibration::{VibrationData, tick_sculk_shrieker};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct SculkShriekerBlockEntity {
    pub position: BlockPos,
    pub warning_level: Mutex<i32>,
    pub shrieking_can_summon: AtomicBool,
    /// Vanilla `SculkShriekerBlockEntity.vibrationData`, saved under the
    /// `listener` NBT key: the shrieker is a game-event listener (radius 8,
    /// `#minecraft:shrieker_can_listen`) and tracks in-flight vibrations like
    /// a sculk sensor.
    pub vibration: Mutex<VibrationData>,
}

impl BlockEntity for SculkShriekerBlockEntity {
    fn resource_location(&self) -> &'static str {
        Self::ID
    }

    fn get_position(&self) -> BlockPos {
        self.position
    }

    fn from_nbt(nbt: &rocketmc_nbt::compound::NbtCompound, position: BlockPos) -> Self
    where
        Self: Sized,
    {
        let warning_level = nbt.get_int("warning_level").unwrap_or(0);
        Self {
            position,
            warning_level: Mutex::new(warning_level),
            shrieking_can_summon: AtomicBool::new(false),
            vibration: Mutex::new(
                nbt.get_compound("listener")
                    .map_or_else(VibrationData::default, VibrationData::read_nbt),
            ),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        if let Ok(warning_level) = self.warning_level.lock() {
            nbt.put_int("warning_level", *warning_level);
        }
        if let Ok(vibration) = self.vibration.lock() {
            nbt.put_compound("listener", vibration.write_nbt());
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        nbt.put_int("warning_level", *self.warning_level.try_lock().ok()?);
        nbt.put_compound("listener", self.vibration.try_lock().ok()?.write_nbt());
        Some(nbt)
    }

    fn tick(&self, world: &Arc<World>) {
        // Vanilla `VibrationSystem.Ticker.tick` for the shrieker: the selected
        // vibration travels to the shrieker, which then shrieks (with the
        // vibration's player as the source).
        tick_sculk_shrieker(world, &self.position, &self.vibration);
    }

    fn on_block_replaced(self: Arc<Self>, world: &Arc<World>, position: &BlockPos) {
        if self.shrieking_can_summon.swap(false, Ordering::Relaxed) {
            let warning_level = *self
                .warning_level
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            SculkShriekerBlock::respond(world, position, warning_level);
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl SculkShriekerBlockEntity {
    pub const ID: &'static str = "minecraft:sculk_shrieker";
    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            warning_level: Mutex::new(0),
            shrieking_can_summon: AtomicBool::new(false),
            vibration: Mutex::new(VibrationData::empty()),
        }
    }
}
