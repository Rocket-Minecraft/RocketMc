use rocketmc_data::BlockState;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::Sound;
use rocketmc_util::math::position::BlockPos;
use std::sync::Arc;

use crate::entity::{
    Entity, EntityBase,
    mob::{Mob, MobEntity, skeleton::SkeletonEntityBase},
};

pub struct ParchedSkeletonEntity {
    entity: Arc<SkeletonEntityBase>,
}

impl ParchedSkeletonEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let entity = SkeletonEntityBase::new(entity);
        let parched = Self { entity };
        Arc::new(parched)
    }
}

// Weakness immunity lives in `LivingEntity::can_be_affected`.
impl Mob for ParchedSkeletonEntity {
    fn wants_to_pick_up(&self, stack: &ItemStack) -> bool {
        super::wants_to_pick_up(self, stack)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityParchedStep, 0.15, 1.0);
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.entity.mob_entity
    }

    // Vanilla `Parched.getArrow`: arrows inflict Weakness for 600 ticks.
    fn get_arrow(
        &self,
        arrow: crate::entity::projectile::arrow::ArrowEntity,
    ) -> crate::entity::projectile::arrow::ArrowEntity {
        super::tip_arrow(arrow, "minecraft:weakness", 600)
    }
}
