use crate::entity::projectile::owner::ProjectileOwner;
use rocketmc_data::damage::DamageType;
use rocketmc_data::tag;
use rocketmc_util::math::vector3::Vector3;
use std::sync::LazyLock;
use std::{
    f64,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

use crate::{
    entity::{
        Entity, EntityBase,
        living::LivingEntity,
        projectile::{ProjectileHit, ThrownItemEntity},
        projectile_deflection::ProjectileDeflectionType,
    },
    server::Server,
    world::SimpleExplosionDamageCalculator,
};

const DEFAULT_DEFLECT_COOLDOWN: u8 = 5;
pub const WIND_CHARGE_GRAVITY: f64 = 0.0;

enum WindChargeKind {
    Normal { deflect_cooldown: AtomicU8 },
    Breeze,
}

pub struct WindChargeEntity {
    kind: WindChargeKind,
    thrown_item_entity: ThrownItemEntity,
}

pub static WIND_CHARGE_EXPLOSION_DAMAGE_CALCULATOR: LazyLock<Arc<SimpleExplosionDamageCalculator>> =
    LazyLock::new(|| {
        Arc::new(SimpleExplosionDamageCalculator::new(
            // The burst itself deals no damage: a direct entity hit deals the
            // single point of impact damage in `on_hit`, the explosion only
            // knocks entities back (vanilla `WindChargeExplosionDamageCalculator`).
            false,
            // Player-thrown wind charges deal 22% more knockback than a
            // regular explosion of the same size.
            Some(1.22),
            Some(tag::Block::MINECRAFT_BLOCKS_WIND_CHARGE_EXPLOSIONS.1),
        ))
    });

pub static BREEZE_WIND_CHARGE_EXPLOSION_DAMAGE_CALCULATOR: LazyLock<
    Arc<SimpleExplosionDamageCalculator>,
> = LazyLock::new(|| {
    Arc::new(SimpleExplosionDamageCalculator::new(
        false,
        // Breeze wind charges cover a much larger radius but deal 40% less
        // knockback than a regular explosion.
        Some(0.6),
        Some(tag::Block::MINECRAFT_BLOCKS_WIND_CHARGE_EXPLOSIONS.1),
    ))
});

impl WindChargeEntity {
    #[must_use]
    pub const fn new_normal(thrown_item_entity: ThrownItemEntity) -> Self {
        Self {
            kind: WindChargeKind::Normal {
                deflect_cooldown: AtomicU8::new(DEFAULT_DEFLECT_COOLDOWN),
            },
            thrown_item_entity,
        }
    }

    #[must_use]
    pub const fn new_breeze(thrown_item_entity: ThrownItemEntity) -> Self {
        Self {
            kind: WindChargeKind::Breeze,
            thrown_item_entity,
        }
    }

    pub const fn deflect_cooldown(&self) -> Option<&AtomicU8> {
        if let WindChargeKind::Normal {
            deflect_cooldown, ..
        } = &self.kind
        {
            Some(deflect_cooldown)
        } else {
            None
        }
    }

    pub fn create_explosion(&self, position: Vector3<f64>) {
        let (power, calculator, sound) = match self.kind {
            WindChargeKind::Normal { .. } => (
                1.2,
                WIND_CHARGE_EXPLOSION_DAMAGE_CALCULATOR.clone(),
                rocketmc_data::sound::Sound::EntityWindChargeWindBurst,
            ),
            WindChargeKind::Breeze => (
                3.0,
                BREEZE_WIND_CHARGE_EXPLOSION_DAMAGE_CALCULATOR.clone(),
                rocketmc_data::sound::Sound::EntityBreezeWindBurst,
            ),
        };
        let source_type = match self.kind {
            WindChargeKind::Normal { .. } => &rocketmc_data::entity::EntityType::WIND_CHARGE,
            WindChargeKind::Breeze => &rocketmc_data::entity::EntityType::BREEZE_WIND_CHARGE,
        };
        // Vanilla wind-charge bursts play their own whoosh sound and render the
        // gust emitters instead of the generic explosion sound and particles.
        self.get_entity().world.load().explode_wind_charge(
            position,
            power,
            calculator,
            sound,
            rocketmc_data::particle::Particle::GustEmitterSmall,
            rocketmc_data::particle::Particle::GustEmitterLarge,
            Some(source_type),
        );
    }

    pub fn deflect(
        &mut self,
        deflection: &ProjectileDeflectionType,
        deflector: Option<&dyn EntityBase>,
    ) -> bool {
        if let Some(cooldown) = self.deflect_cooldown()
            && cooldown.load(Ordering::Relaxed) > 0
        {
            return false;
        }

        deflection.deflect(self, deflector);
        true
    }

    /// Vanilla: attacking a wind charge in mid-air deflects it instead of
    /// dealing damage — ownership transfers to the deflector and the charge
    /// is re-launched along their look direction. Normal (player-thrown)
    /// charges carry the 5-tick `deflect_cooldown` guard; breeze charges
    /// deflect unconditionally. Returns false when still on cooldown, in
    /// which case the punch falls through to the normal damage path.
    pub fn deflect_from_attack(&self, deflector: &Entity) -> bool {
        if let Some(cooldown) = self.deflect_cooldown()
            && cooldown.load(Ordering::Relaxed) > 0
        {
            return false;
        }

        self.thrown_item_entity.owner.set(Some(deflector));
        let look = deflector.rotation().to_f64();
        let speed = self
            .thrown_item_entity
            .entity
            .velocity
            .load()
            .length()
            .max(1.5);
        self.thrown_item_entity
            .entity
            .velocity
            .store(look.normalize().multiply(speed, speed, speed));
        self.thrown_item_entity
            .entity
            .velocity_dirty
            .store(true, Ordering::Relaxed);
        true
    }
}

impl EntityBase for WindChargeEntity {
    fn get_projectile_owner(&self) -> Option<&ProjectileOwner> {
        Some(&self.thrown_item_entity.owner)
    }

    fn tick(&self, caller: &dyn EntityBase, _server: &Server) {
        // Vanilla `AbstractWindCharge.getInertia()` is 1.0 in air and in water:
        // wind charges never slow down. `ThrownItemEntity::process_tick`
        // applies the generic projectile drag (0.99, or 0.8 in water), so
        // undo exactly that factor first; gravity is 0, so net speed is kept.
        let entity = self.get_entity();
        let drag = if entity.touching_water.load(Ordering::Relaxed) {
            0.8
        } else {
            0.99
        };
        let v = entity.velocity.load();
        entity
            .velocity
            .store(v.multiply(1.0 / drag, 1.0 / drag, 1.0 / drag));

        self.thrown_item_entity.process_tick(caller);

        if let Some(cooldown) = self.deflect_cooldown() {
            let cooldown_ticks = cooldown.load(Ordering::Relaxed);
            if cooldown_ticks > 0 {
                cooldown.store(cooldown_ticks - 1, Ordering::Relaxed);
            }
        }
    }

    fn get_entity(&self) -> &Entity {
        &self.thrown_item_entity.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        None
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }

    fn on_hit(&self, hit: ProjectileHit) {
        let hit_pos = hit.hit_pos();
        // Vanilla `AbstractWindCharge`: a block hit bursts 0.25 blocks off the
        // struck face (`hit location + face normal * 0.25`), an entity hit
        // bursts at the charge's own position, which is still its position
        // from before this tick's move because vanilla processes the hit
        // before `setPos`. Bursting exactly on the surface (as before) put the
        // centre inside the block's plane, cutting exposure and launch height.
        let explosion_pos = match &hit {
            ProjectileHit::Block { face, .. } => {
                let n = face.to_offset();
                Vector3::new(
                    hit_pos.x + f64::from(n.x) * 0.25,
                    hit_pos.y + f64::from(n.y) * 0.25,
                    hit_pos.z + f64::from(n.z) * 0.25,
                )
            }
            ProjectileHit::Entity { .. } => self.get_entity().last_pos.load(),
        };
        if let ProjectileHit::Entity { ref entity, .. } = hit {
            let world = self.get_entity().world.load();
            let owner = self.thrown_item_entity.owner.get(&world);

            let _ = entity.damage_with_context(
                entity.as_ref(),
                1.0,
                DamageType::WIND_CHARGE,
                Some(hit_pos),
                Some(self.get_entity()),
                owner.as_deref(),
            );
        }
        self.create_explosion(explosion_pos);
    }
}
