use crate::entity::projectile::owner::ProjectileOwner;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rocketmc_util::math::vector3::Vector3;

use crate::{
    entity::{
        Entity, EntityBase,
        projectile::{ProjectileHit, ThrownItemEntity, fireball::INITIAL_ACCELERATION_POWER},
    },
    server::Server,
};

const GRAVITY: f64 = 0.0;
/// Vanilla `AbstractHurtingProjectile`: fireballs accelerate toward their
/// flight direction each tick and only keep 95% of their velocity (80% in
/// water), converging to ~1.6 blocks/tick.
const AIR_INERTIA: f64 = 0.95;
const WATER_INERTIA: f64 = 0.8;

pub struct SmallFireballEntity {
    pub thrown: ThrownItemEntity,
    /// Per-tick acceleration power (vanilla `xPower`-style, default 0.1),
    /// stored as bits so the tick loop stays allocation-free.
    acceleration_power: AtomicU64,
}

impl SmallFireballEntity {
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
            acceleration_power: AtomicU64::new(INITIAL_ACCELERATION_POWER.to_bits()),
        }
    }

    #[must_use]
    pub fn new_shot(entity: Entity, shooter: &Entity, direction: Vector3<f64>) -> Self {
        let thrown = ThrownItemEntity::new(entity, shooter, GRAVITY);
        let accel = INITIAL_ACCELERATION_POWER;
        thrown
            .entity
            .velocity
            .store(direction.normalize().multiply(accel, accel, accel));
        Self {
            thrown,
            acceleration_power: AtomicU64::new(accel.to_bits()),
        }
    }
}

impl EntityBase for SmallFireballEntity {
    fn get_projectile_owner(&self) -> Option<&ProjectileOwner> {
        Some(&self.thrown.owner)
    }

    fn tick(&self, caller: &dyn EntityBase, _server: &Server) {
        // Vanilla `AbstractHurtingProjectile.tick` (same shape as the ghast
        // `FireballEntity`): accelerate along the current flight direction
        // and apply the 95%/80% inertia — a small fireball used to keep its
        // spawn velocity of 0.1 blocks/tick (~2 m/s) and visibly crawl toward
        // its target.
        let entity = self.get_entity();
        let mut velocity = entity.velocity.load();
        let inertia = if entity.touching_water.load(Ordering::Relaxed) {
            WATER_INERTIA
        } else {
            AIR_INERTIA
        };
        let accel = f64::from_bits(self.acceleration_power.load(Ordering::Relaxed));
        if velocity.length() > 1.0e-6 {
            let norm = velocity.normalize();
            velocity = norm
                .multiply(accel, accel, accel)
                .add(&velocity)
                .multiply(inertia, inertia, inertia);
            entity.velocity.store(velocity);
        }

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

    fn on_hit(&self, hit: ProjectileHit) {
        match hit {
            ProjectileHit::Entity { ref entity, .. } => {
                entity
                    .get_entity()
                    .set_on_fire_for_by_entity(5.0, self.get_entity().entity_id);
                let world = self.get_entity().world.load();
                let owner = self.thrown.owner.get(&world);
                let _ = entity.damage_with_context(
                    entity.as_ref(),
                    5.0,
                    rocketmc_data::damage::DamageType::FIREBALL,
                    None,
                    Some(self),
                    Some(owner.as_deref().unwrap_or(self)),
                );
            }
            ProjectileHit::Block { pos, face, .. } => {
                // Try to place fire
                let block_to_place = match face {
                    rocketmc_data::BlockDirection::Up => pos.up(),
                    rocketmc_data::BlockDirection::Down => pos.down(),
                    rocketmc_data::BlockDirection::North => pos.north(),
                    rocketmc_data::BlockDirection::South => pos.south(),
                    rocketmc_data::BlockDirection::West => pos.west(),
                    rocketmc_data::BlockDirection::East => pos.east(),
                };
                let world = self.get_entity().world.load();
                let fire_state = rocketmc_data::Block::FIRE.default_state.id;
                world.set_block_state(
                    &block_to_place,
                    fire_state,
                    rocketmc_world::world::BlockFlags::NOTIFY_ALL,
                );
            }
        }
    }
}
