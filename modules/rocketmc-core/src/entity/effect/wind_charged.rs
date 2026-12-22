use rocketmc_data::damage::DamageType;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::Sound;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::effect::MobEffect;
use crate::entity::living::LivingEntity;
use crate::entity::projectile::wind_charge::BREEZE_WIND_CHARGE_EXPLOSION_DAMAGE_CALCULATOR;

pub struct WindChargedMobEffect;

impl MobEffect for WindChargedMobEffect {
    fn on_mob_death(&self, living: &LivingEntity, _amplifier: u8, _damage_type: &DamageType) {
        let world = living.entity.world.load();
        let pos = living.entity.pos.load();
        let height = living.entity.height();
        let center = Vector3::new(pos.x, pos.y + f64::from(height) / 2.0, pos.z);

        // gustStrength = 3.0 + random * 2.0
        let gust_strength = 3.0 + rand::random::<f32>() * 2.0;

        // The burst is a wind-charge explosion: the packet itself carries the
        // wind burst sound and gust particles, so no separate play_sound call
        // is needed (that would play the sound twice).
        world.explode_wind_charge(
            center,
            gust_strength,
            BREEZE_WIND_CHARGE_EXPLOSION_DAMAGE_CALCULATOR.clone(),
            Sound::EntityBreezeWindBurst,
            Particle::GustEmitterSmall,
            Particle::GustEmitterLarge,
            None,
        );
    }
}
