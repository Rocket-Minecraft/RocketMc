use rocketmc_data::damage::DamageType;
use rocketmc_data::enchantment::LevelBasedValue;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::Sound;
use rocketmc_util::math::vector3::Vector3;

use crate::world::{ExplosionInteraction, SimpleExplosionDamageCalculator};

/// Enchantment entity effect that produces an explosion at an offset position.
///
/// Vanilla implements `minecraft:explode` with a wind-charge-style damage
/// calculator: no entity damage, no block destruction, a level-scaled
/// knockback multiplier and (optionally) a set of immune blocks. The mace's
/// Wind Burst enchantment uses it to bounce the attacker off the victim.
#[derive(Clone, Debug, PartialEq)]
pub struct ExplodeEffect {
    pub attribute_to_user: bool,
    pub damage_type: Option<&'static DamageType>,
    pub knockback_multiplier: Option<LevelBasedValue>,
    pub immune_blocks: Option<&'static str>,
    pub offset: Vector3<f64>,
    pub radius: LevelBasedValue,
    pub create_fire: bool,
    pub block_interaction: ExplosionInteraction,
    pub small_particle: Option<Particle>,
    pub large_particle: Option<Particle>,
    pub sound: Option<Sound>,
}

impl ExplodeEffect {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub const fn new(
        attribute_to_user: bool,
        damage_type: Option<&'static DamageType>,
        knockback_multiplier: Option<LevelBasedValue>,
        immune_blocks: Option<&'static str>,
        offset: Vector3<f64>,
        radius: LevelBasedValue,
        create_fire: bool,
        block_interaction: ExplosionInteraction,
        small_particle: Option<Particle>,
        large_particle: Option<Particle>,
        sound: Option<Sound>,
    ) -> Self {
        Self {
            attribute_to_user,
            damage_type,
            knockback_multiplier,
            immune_blocks,
            offset,
            radius,
            create_fire,
            block_interaction,
            small_particle,
            large_particle,
            sound,
        }
    }

    #[must_use]
    pub fn calculate_radius(&self, level: i32) -> f32 {
        self.radius.calculate(level).max(0.0)
    }

    #[must_use]
    pub fn calculate_knockback(&self, level: i32) -> Option<f32> {
        self.knockback_multiplier
            .as_ref()
            .map(|kb| kb.calculate(level))
    }
}

impl super::EnchantmentEntityEffectExt for ExplodeEffect {
    fn apply(
        &self,
        world: &std::sync::Arc<crate::world::World>,
        enchantment_level: i32,
        _owner: Option<&std::sync::Arc<crate::entity::player::Player>>,
        _entity: Option<&crate::entity::Entity>,
        position: Vector3<f64>,
    ) {
        let r = self.calculate_radius(enchantment_level);
        let center = position + self.offset;

        // Vanilla `ExplodeEffect` builds a wind-charge-style explosion: the
        // burst knocks entities back (scaled by the level-based multiplier)
        // without dealing damage or destroying blocks. Fire-creating effects
        // keep their block interaction so surviving positions can ignite.
        let knockback = self.calculate_knockback(enchantment_level);
        let calculator = std::sync::Arc::new(SimpleExplosionDamageCalculator::new(
            false,
            knockback,
            resolve_immune_blocks(self.immune_blocks),
        ));

        let sound = self.sound.unwrap_or(Sound::EntityGenericExplode);
        let small_particle = self.small_particle.unwrap_or(Particle::Explosion);
        let large_particle = self.large_particle.unwrap_or(Particle::ExplosionEmitter);

        if self.create_fire {
            // Fire explosions go through the general path (game-rule aware
            // block interaction, fire placement) but keep the custom visuals.
            let block_interaction = world.get_block_interaction(self.block_interaction);
            let explosion = crate::world::Explosion::new(r, center, block_interaction)
                .with_damage_calculator(calculator)
                .with_visuals(sound, small_particle, large_particle);
            world.run_explosion(&explosion, center, r);
        } else {
            world.explode_wind_charge(
                center,
                r,
                calculator,
                sound,
                small_particle,
                large_particle,
                None,
            );
        }
    }
}

/// Resolves a `#minecraft:...` block-tag reference into its member block IDs
/// (e.g. `#minecraft:blocks_wind_charge_explosions`).
fn resolve_immune_blocks(reference: Option<&str>) -> Option<&'static [u16]> {
    let name = reference?.strip_prefix('#').unwrap_or(reference?);
    let name = if name.contains(':') {
        name.to_ascii_lowercase()
    } else {
        format!("minecraft:{name}")
    };
    rocketmc_data::tag::get_tag_ids(rocketmc_data::tag::RegistryKey::Block, &name)
}
