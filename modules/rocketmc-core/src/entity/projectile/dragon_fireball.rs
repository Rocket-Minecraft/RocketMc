use crate::entity::projectile::owner::ProjectileOwner;
use std::sync::atomic::AtomicBool;

use rocketmc_data::{
    effect::StatusEffect, entity::EntityType, item::Item, item_stack::ItemStack, world::WorldEvent,
};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::{position::BlockPos, vector3::Vector3};

use crate::entity::{
    Entity, EntityBase,
    area_effect_cloud::AreaEffectCloudEntity,
    projectile::{ProjectileHit, ThrownItemEntity},
};
use crate::server::Server;

const GRAVITY: f64 = 0.0;
/// Vanilla dragon fireball speed (no gravity, straight flight).
const SPEED: f64 = 1.0;
/// Vanilla `DragonFireball#onHit`: the lingering breath cloud lasts 3 s.
const CLOUD_DURATION: i32 = 60;
/// ~5-6 block diameter, like vanilla's dragon-breath cloud.
const CLOUD_RADIUS: f32 = 3.0;

pub struct DragonFireballEntity {
    pub thrown: ThrownItemEntity,
    pub has_hit: AtomicBool,
}

impl DragonFireballEntity {
    #[must_use]
    pub const fn new(entity: Entity) -> Self {
        let thrown = ThrownItemEntity {
            entity,
            owner: ProjectileOwner::none(),
            collides_with_projectiles: false,
            has_hit: AtomicBool::new(false),
            gravity: GRAVITY,
        };

        Self {
            thrown,
            has_hit: AtomicBool::new(false),
        }
    }

    #[must_use]
    pub fn new_shot(entity: Entity, shooter: &Entity, direction: Vector3<f64>) -> Self {
        let thrown = ThrownItemEntity::new(entity, shooter, GRAVITY);
        let vel = direction.normalize().multiply(SPEED, SPEED, SPEED);
        thrown.entity.velocity.store(vel);

        let len = vel.horizontal_length();
        thrown.entity.set_rotation(
            vel.x.atan2(vel.z) as f32 * 57.295_776,
            vel.y.atan2(len) as f32 * 57.295_776,
        );

        Self {
            thrown,
            has_hit: AtomicBool::new(false),
        }
    }
}

impl EntityBase for DragonFireballEntity {
    fn get_projectile_owner(&self) -> Option<&ProjectileOwner> {
        Some(&self.thrown.owner)
    }

    fn write_custom_nbt(&self, _nbt: &mut NbtCompound) {}

    fn read_custom_nbt(&self, _nbt: &NbtCompound) {}

    fn tick(&self, caller: &dyn EntityBase, _server: &Server) {
        self.thrown.process_tick(caller);
    }

    fn get_entity(&self) -> &Entity {
        self.thrown.get_entity()
    }

    fn get_living_entity(&self) -> Option<&crate::entity::living::LivingEntity> {
        None
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }

    /// Vanilla `DragonFireball#onHit`: unlike ghast/wither fireballs the
    /// dragon fireball deals **no impact damage** — it deposits a lingering
    /// dragon-breath effect cloud (Harming II) at the impact point.
    fn on_hit(&self, hit: ProjectileHit) {
        let world = self.get_entity().world.load();
        let hit_pos = hit.hit_pos();

        let cloud_entity = Entity::new(world.clone(), hit_pos, &EntityType::AREA_EFFECT_CLOUD);
        let cloud = AreaEffectCloudEntity::create_with_owner(
            cloud_entity,
            ItemStack::new(0, &Item::DRAGON_BREATH),
            vec![(&StatusEffect::INSTANT_DAMAGE, 1, 0, false, true, true)],
            CLOUD_DURATION,
            CLOUD_RADIUS,
            20,
            20,
            0.5,
            -100,
            self.thrown.owner.owner_uuid(),
        );
        world.spawn_entity(cloud);
        // Vanilla `DragonFireball#onHit`: levelEvent 2006 (splash particles + the dragon breath
        // sound), data -1 when silent / 1 otherwise.
        let silent = self.get_entity().is_silent();
        world.sync_world_event(
            WorldEvent::ParticlesDragonFireballSplash,
            BlockPos::floored_v(hit_pos),
            if silent { -1 } else { 1 },
        );
    }
}
