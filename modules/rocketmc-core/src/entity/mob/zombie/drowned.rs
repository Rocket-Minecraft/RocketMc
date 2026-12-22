use rocketmc_data::BlockState;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_util::math::position::BlockPos;
use std::sync::Arc;

use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::goal::drowned_trident_attack::DrownedTridentAttackGoal;
use crate::entity::ai::goal::zombie_attack::ZombieAttackGoal;
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::living::LivingEntity;
use crate::entity::mob::spawn::{EntitySpawnReason, SpawnGroupData, finalize_spawn};
use crate::entity::mob::zombie::ZombieEntityBase;
use crate::entity::mob::{Mob, MobEntity, RangedAttackMob};
use crate::entity::projectile::arrow::ArrowPickup;
use crate::entity::projectile::trident::TridentEntity;
use crate::entity::r#type::from_type;
use crate::entity::{Entity, EntityBase};
use crate::world::World;
use rand::RngExt;
use rocketmc_data::entity::EntityType;
use rocketmc_data::tag::{Taggable, WorldgenBiome};
use rocketmc_nbt::compound::NbtCompound;
use uuid::Uuid;

const DROWNED_HUNTS: &[Hunt] = &[
    Hunt::new(2, TargetMatch::Type(&EntityType::PLAYER), true).matching(ok_target),
    Hunt::new(3, TargetMatch::VILLAGER_LIKE, false),
    Hunt::new(3, TargetMatch::Type(&EntityType::IRON_GOLEM), true),
    Hunt::new(3, TargetMatch::Type(&EntityType::AXOLOTL), true),
    hunting::baby_turtles(5, true),
];

/// Vanilla `okTarget`: players only at night or in water.
fn ok_target(_hunter: &dyn Mob, target: &LivingEntity, world: &World) -> bool {
    !world.is_bright_outside() || target.entity.is_in_water()
}

pub struct DrownedEntity {
    entity: Arc<ZombieEntityBase>,
}

impl DrownedEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        Self::with_can_break_doors(entity, false)
    }

    #[must_use]
    pub fn with_can_break_doors(entity: Entity, can_break_doors: bool) -> Arc<Self> {
        let entity = ZombieEntityBase::with_targets(
            entity,
            can_break_doors,
            ZombieEntityBase::revenge_goal()
                .ignoring(|entity_type| entity_type == &EntityType::DROWNED),
            DROWNED_HUNTS,
        );
        let zombie = Arc::new(Self { entity });
        {
            // Vanilla drowned addBehaviourGoals: the trident ranged goal, and
            // melee only while not holding a trident.
            let goal_selector = &zombie.entity.mob_entity.goals_selector;
            let mob_dyn: Arc<dyn Mob> = zombie.clone();
            goal_selector.remove_goal::<ZombieAttackGoal>(mob_dyn.as_ref());
            goal_selector.add_goal(
                2,
                ZombieAttackGoal::new(1.0, false)
                    .gated_by(|mob| !DrownedTridentAttackGoal::is_holding_trident(mob)),
            );
            let ranged: Arc<dyn RangedAttackMob> = zombie.clone();
            goal_selector.add_goal(
                2,
                Box::new(DrownedTridentAttackGoal::new(Arc::downgrade(&ranged))),
            )
        };
        zombie
    }
}

impl RangedAttackMob for DrownedEntity {
    /// Vanilla `Drowned.performRangedAttack`: throw the held trident at the
    /// target with a trident's 2.5 speed and 1.0 divergence.
    fn perform_ranged_attack(&self, target: &Arc<dyn EntityBase>, _power: f32) {
        let entity = self.get_entity();
        let world = entity.world.load_full();
        let stack = self
            .entity
            .mob_entity
            .living_entity
            .held_item_from_equipment();
        if stack.item.id != Item::TRIDENT.id {
            return;
        }

        let trident_entity = Entity::new(world.clone(), entity.pos.load(), &EntityType::TRIDENT);
        let trident =
            TridentEntity::new_shot(trident_entity, entity, stack, ArrowPickup::Disallowed);

        let mob_pos = entity.pos.load();
        let target_entity = target.get_entity();
        let target_pos = target_entity.pos.load();
        let target_height = f64::from(target_entity.entity_dimension.load().height);
        let shooter_eye = f64::from(entity.entity_dimension.load().eye_height);

        let dx = target_pos.x - mob_pos.x;
        let dy = (target_pos.y + target_height / 3.0) - (mob_pos.y + shooter_eye);
        let dz = target_pos.z - mob_pos.z;
        let horizontal_distance = dx.hypot(dz);

        trident.set_velocity(dx, dy + horizontal_distance * 0.2, dz, 2.5, 1.0);

        if !entity.silent.load(std::sync::atomic::Ordering::Relaxed) {
            world.play_sound(Sound::EntityDrownedShoot, SoundCategory::Hostile, &mob_pos);
        }

        let trident_arc: Arc<dyn EntityBase> = Arc::new(trident);
        world.spawn_entity(trident_arc);
    }
}

impl crate::entity::custom_sound::CustomSound for DrownedEntity {
    fn death_sound(&self) -> Option<Sound> {
        Some(if self.get_entity().is_in_water() {
            Sound::EntityDrownedDeathWater
        } else {
            Sound::EntityDrownedDeath
        })
    }

    fn hurt_sound(&self) -> Option<Sound> {
        Some(if self.get_entity().is_in_water() {
            Sound::EntityDrownedHurtWater
        } else {
            Sound::EntityDrownedHurt
        })
    }
}

impl Mob for DrownedEntity {
    fn finalize_spawn(
        &self,
        world: &Arc<World>,
        reason: EntitySpawnReason,
        group_data: Option<SpawnGroupData>,
    ) -> Option<SpawnGroupData> {
        let group_data = self.entity.default_finalize_spawn(world, group_data);
        let pos = self.get_entity().block_pos.load();
        let is_trident_drowned = self
            .entity
            .mob_entity
            .living_entity
            .held_item_from_equipment()
            .item
            .id
            == Item::TRIDENT.id;
        let can_spawn_jockey = reason == EntitySpawnReason::Natural
            && !self.entity.mob_entity.living_entity.is_baby()
            && is_trident_drowned
            && !world
                .get_biome(&pos)
                .has_tag(&WorldgenBiome::MINECRAFT_IS_RIVER)
            && self.get_random().random::<f32>() < 0.5;
        if can_spawn_jockey {
            let mount = from_type(
                &EntityType::ZOMBIE_NAUTILUS,
                self.get_entity().pos.load(),
                world,
                Uuid::new_v4(),
            );
            finalize_spawn(&mount, world, EntitySpawnReason::Jockey, None);
            self.get_mob_entity().set_pending_vehicle(mount);
        }
        group_data
    }

    fn as_custom_sound(&self) -> Option<&dyn crate::entity::custom_sound::CustomSound> {
        Some(self)
    }

    /// Vanilla `Drowned.getAmbientSound`: a wet variant while in water.
    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(if self.get_entity().is_in_water() {
            Sound::EntityDrownedAmbientWater
        } else {
            Sound::EntityDrownedAmbient
        })
    }

    fn xp_reward(&self) -> u32 {
        self.entity.xp_reward()
    }

    fn can_hold_item(&self, stack: &ItemStack) -> bool {
        self.entity.can_hold_item(stack)
    }

    fn wants_to_pick_up(&self, stack: &ItemStack) -> bool {
        !stack
            .item
            .has_tag(&rocketmc_data::tag::Item::MINECRAFT_SPEARS)
            && super::wants_to_pick_up(self, stack)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityDrownedStep, 0.15, 1.0);
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.entity.mob_entity
    }

    fn spawn_as_baby(&self) -> bool {
        self.entity.spawn_as_baby()
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        self.entity.mob_write_nbt(nbt);
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.entity.mob_read_nbt(nbt);
    }
}
