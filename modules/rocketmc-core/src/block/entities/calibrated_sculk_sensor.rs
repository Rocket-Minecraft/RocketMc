use std::sync::{Arc, Mutex};

use super::BlockEntity;
use crate::world::World;
use crate::world::vibration::{self, CALIBRATED_SCULK_SENSOR_LISTENER_RANGE, VibrationData};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;

pub struct CalibratedSculkSensorBlockEntity {
    pub position: BlockPos,
    pub last_vibration_frequency: Mutex<i32>,
    /// Vanilla `VibrationSystem.Data`, saved under the `listener` NBT key.
    pub vibration: Mutex<VibrationData>,
}

impl BlockEntity for CalibratedSculkSensorBlockEntity {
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
        let last_vibration_frequency = nbt.get_int("last_vibration_frequency").unwrap_or(0);
        Self {
            position,
            last_vibration_frequency: Mutex::new(last_vibration_frequency),
            vibration: Mutex::new(
                nbt.get_compound("listener")
                    .map_or_else(VibrationData::default, VibrationData::read_nbt),
            ),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        if let Ok(freq) = self.last_vibration_frequency.lock() {
            nbt.put_int("last_vibration_frequency", *freq);
        }
        if let Ok(vibration) = self.vibration.lock() {
            nbt.put_compound("listener", vibration.write_nbt());
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        nbt.put_int(
            "last_vibration_frequency",
            *self.last_vibration_frequency.try_lock().ok()?,
        );
        nbt.put_compound("listener", self.vibration.try_lock().ok()?.write_nbt());
        Some(nbt)
    }

    fn tick(&self, world: &Arc<World>) {
        vibration::tick_sculk_sensor(
            world,
            &self.position,
            &self.vibration,
            CALIBRATED_SCULK_SENSOR_LISTENER_RANGE,
        );
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl CalibratedSculkSensorBlockEntity {
    pub const ID: &'static str = "minecraft:calibrated_sculk_sensor";
    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            last_vibration_frequency: Mutex::new(0),
            vibration: Mutex::new(VibrationData::empty()),
        }
    }
}
