use super::BlockEntity;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::random::RandomGenerator;
use rocketmc_util::random::legacy_rand::LegacyRand;
use rocketmc_world::generation::feature::features::sculk::SculkLevel;
use rocketmc_world::generation::feature::features::sculk::spreader::SculkSpreader;
use rocketmc_world::world::BlockFlags;
use std::sync::{Arc, Mutex};

use rocketmc_data::BlockDirection;
use rocketmc_data::BlockState;
use rocketmc_data::BlockStateId;
use rocketmc_data::block_properties::is_air;
use rocketmc_data::fluid::Fluid;

use crate::plugin::api::events::block::sculk_bloom::SculkBloomEvent;
use crate::world::World;

pub struct SculkCatalystBlockEntity {
    pub position: BlockPos,
    pub decay_delay: Mutex<i32>,
    /// Vanilla `SculkCatalystBlockEntity.catalystListener.spreader`:
    /// charge cursors fed by mob deaths, ticked against the live level.
    pub spreader: Mutex<SculkSpreader>,
}

/// Live-level adapter for the worldgen `SculkLevel` trait, so the catalyst
/// spreader reads and writes real chunk data. Unloaded positions read as
/// `None`, which the spreader treats as a solid obstacle.
struct WorldSculkView {
    world: Arc<World>,
}

impl SculkLevel for WorldSculkView {
    fn sculk_get(&self, pos: BlockPos) -> Option<BlockStateId> {
        self.world.get_block_state_id_if_loaded(&pos)
    }

    fn sculk_set(&mut self, pos: BlockPos, state: &'static BlockState) {
        self.world
            .set_block_state(&pos, state.id, BlockFlags::NOTIFY_ALL);
    }

    fn sculk_is_air(&self, pos: BlockPos) -> bool {
        self.world
            .get_block_state_id_if_loaded(&pos)
            .is_none_or(is_air)
    }

    fn sculk_is_water_source(&self, pos: BlockPos) -> bool {
        let (fluid, fluid_state) = self.world.get_fluid_and_fluid_state(&pos);
        fluid.id == Fluid::WATER.id && fluid_state.is_source
    }

    fn sculk_is_water(&self, pos: BlockPos) -> bool {
        self.world.get_fluid(&pos).id == Fluid::WATER.id
    }

    fn sculk_is_face_sturdy(&self, pos: BlockPos, face: BlockDirection) -> bool {
        self.world.get_block_state(&pos).is_side_solid(face)
    }

    fn sculk_is_full_cube(&self, pos: BlockPos) -> bool {
        self.world.get_block_state(&pos).is_full_cube()
    }
}

impl BlockEntity for SculkCatalystBlockEntity {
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
        let decay_delay = nbt.get_int("decay_delay").unwrap_or(0);
        let mut spreader = SculkSpreader::new_level_spreader();
        spreader.read_nbt(nbt);
        Self {
            position,
            decay_delay: Mutex::new(decay_delay),
            spreader: Mutex::new(spreader),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        if let Ok(decay_delay) = self.decay_delay.lock() {
            nbt.put_int("decay_delay", *decay_delay);
        }
        if let Ok(spreader) = self.spreader.lock() {
            spreader.write_nbt(nbt);
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        nbt.put_int("decay_delay", *self.decay_delay.try_lock().ok()?);
        if let Ok(spreader) = self.spreader.lock() {
            spreader.write_nbt(&mut nbt);
        }
        Some(nbt)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    /// Vanilla `SculkCatalystBlockEntity.Ticker`: every tick, run one round of
    /// cursor updates against the live level. While charge is in flight the
    /// catalyst's `bloom` block-state property stays on, mirroring vanilla's
    /// bloom animation; `on_scheduled_tick` turns it off.
    fn tick(&self, world: &Arc<World>) {
        let mut spreader = self
            .spreader
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if spreader.is_empty() {
            return;
        }

        let mut view = WorldSculkView {
            world: world.clone(),
        };
        let mut random =
            RandomGenerator::Legacy(LegacyRand::from_seed(world.get_world_age() as u64));
        spreader.update_cursors(&mut view, self.position, &mut random, true);

        // Bloom while charge is in flight; the scheduled tick clears it ~0.4 s
        // after the catalyst goes quiet.
        let state_id = world.get_block_state_id(&self.position);
        let mut props =
            rocketmc_data::block_properties::SculkCatalystLikeProperties::from_state_id(state_id);
        if !props.r#bloom {
            // Vanilla `CatalystListener.bloom`: loud, slightly randomised pitch.
            world.play_sound_fine(
                rocketmc_data::sound::Sound::BlockSculkCatalystBloom,
                rocketmc_data::sound::SoundCategory::Blocks,
                &self.position.to_centered_f64(),
                2.0,
                rand::random::<f32>().mul_add(0.4, 0.6),
            );
            props.r#bloom = true;
            world.set_block_state(
                &self.position,
                props.to_state_id(&rocketmc_data::Block::SCULK_CATALYST),
                BlockFlags::NOTIFY_ALL,
            );
        }
        world.schedule_block_tick(
            &rocketmc_data::Block::SCULK_CATALYST,
            self.position,
            8,
            rocketmc_world::tick::TickPriority::Normal,
        );
    }
}

impl SculkCatalystBlockEntity {
    pub const ID: &'static str = "minecraft:sculk_catalyst";
    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            decay_delay: Mutex::new(0),
            spreader: Mutex::new(SculkSpreader::new_level_spreader()),
        }
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.spreader
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    /// Vanilla `CatalystListener.handleGameEvent` for `ENTITY_DIE`: the dead
    /// mob's experience reward becomes sculk charge seeded at the death
    /// position. The cancellable `SculkBloomEvent` fires before the charge
    /// is added.
    pub fn receive_charge(&self, world: &Arc<World>, death_pos: BlockPos, charge: i32) {
        if charge <= 0 {
            return;
        }
        let mut event = SculkBloomEvent::new(self.position, world.clone(), charge);
        if let Some(server) = world.server.upgrade() {
            server.plugin_manager.fire_blocking(&server, &mut event);
        }
        if event.cancelled {
            return;
        }
        self.spreader
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .add_cursors(death_pos, charge);
    }
}
