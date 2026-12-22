use rocketmc_data::BlockState;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::Sound;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::entity::{
    Entity, EntityBase,
    mob::{Mob, MobEntity, equipment::RegionalDifficulty, skeleton::SkeletonEntityBase},
};
use crate::world::World;

pub struct SkeletonEntity {
    entity: Arc<SkeletonEntityBase>,
}

impl SkeletonEntity {
    /// The shared skeleton-family state, including the stray conversion timers.
    #[must_use]
    pub fn base(&self) -> &SkeletonEntityBase {
        &self.entity
    }

    pub fn new(entity: Entity) -> Arc<Self> {
        let entity = SkeletonEntityBase::new(entity);
        let skeleton = Self { entity };
        Arc::new(skeleton)
    }
}

impl Mob for SkeletonEntity {
    fn wants_to_pick_up(&self, stack: &ItemStack) -> bool {
        super::wants_to_pick_up(self, stack)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntitySkeletonStep, 0.15, 1.0);
    }

    /// Vanilla `Skeleton.tick`: a skeleton kept in powder snow converts to a
    /// stray. Bogged and parched take freezing damage instead.
    fn mob_tick(&self, caller: &dyn EntityBase) {
        let _ = self.entity.tick_stray_conversion(self, caller);
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.entity.mob_entity
    }

    fn populate_default_equipment_slots(
        &self,
        world: &Arc<World>,
        difficulty: &RegionalDifficulty,
    ) {
        self.entity
            .populate_default_equipment_slots(world, difficulty);
    }

    fn populate_default_equipment_enchantments(&self, difficulty: &RegionalDifficulty) {
        self.entity
            .populate_default_equipment_enchantments(difficulty);
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        let conversion_time = self.entity.stray_conversion_time.load(Ordering::Relaxed);
        nbt.put_int(
            "StrayConversionTime",
            if conversion_time >= 0 {
                conversion_time
            } else {
                -1
            },
        );
        nbt.put_int(
            "InPowderSnowTime",
            self.entity.in_powder_snow_time.load(Ordering::Relaxed),
        );
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(conversion_time) = nbt.get_int("StrayConversionTime")
            && conversion_time >= 0
        {
            self.entity
                .stray_conversion_time
                .store(conversion_time, Ordering::Relaxed);
            if conversion_time > 0 {
                self.get_entity().set_synced_data(
                    rocketmc_data::tracked_data::skeleton::DATA_STRAY_CONVERSION_ID,
                    true,
                );
            }
        }
        if let Some(in_powder_snow_time) = nbt.get_int("InPowderSnowTime") {
            self.entity
                .in_powder_snow_time
                .store(in_powder_snow_time.max(0), Ordering::Relaxed);
        }
    }
}
