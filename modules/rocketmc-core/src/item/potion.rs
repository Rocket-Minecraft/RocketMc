use crate::entity::living::{EffectSource, LivingEntity};
use rocketmc_data::effect::StatusEffect;
use rocketmc_data::item_stack::ItemStack;

/// Utilities for reading potion contents from an `ItemStack` and applying effects.
pub struct PotionContents;

/// Source context for applying potion effects (affects scaling rules).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PotionApplicationSource {
    /// Normal application (drinking / witch raid drink): exact durations.
    Normal,
    /// Splash potion impact: distance-scaled durations with vanilla's
    /// round-half-up and the "no effect if 1 second or less" gate.
    Splash,
    /// `AreaEffectCloud` application: fixed quarter duration and half instant
    /// potency, independent of where the entity stands in the cloud.
    AreaEffectCloud,
    Arrow,
}

impl PotionApplicationSource {
    const fn instant_scale(self, scale: f32) -> Option<f32> {
        match self {
            Self::AreaEffectCloud => Some(0.5),
            Self::Arrow => None,
            Self::Normal | Self::Splash => Some(scale),
        }
    }

    /// Returns the duration to apply, or `None` when the scaled duration is
    /// too short to apply at all (vanilla `MobEffectInstance.endsWithin(20)`,
    /// only ever reached from the splash path).
    fn scaled_duration(self, duration: i32, scale: f32) -> Option<i32> {
        match self {
            Self::Splash => {
                let scaled = (duration as f32 * scale + 0.5) as i32;
                (scaled > 20).then_some(scaled)
            }
            Self::AreaEffectCloud => Some((duration as f32 * 0.25) as i32),
            Self::Normal | Self::Arrow => {
                let scaled = (duration as f32 * scale) as i32;
                Some(scaled.max(1))
            }
        }
    }
}

impl PotionContents {
    /// Read effects from an `ItemStack`'s `PotionContents` data component.
    #[must_use]
    pub fn read_potion_effects(
        stack: &ItemStack,
    ) -> Vec<(&'static StatusEffect, i32, u8, bool, bool, bool)> {
        // Prefer generated potion id if present, otherwise use custom_effects
        if let Some(pc) =
            stack.get_data_component::<rocketmc_data::data_component_impl::PotionContentsImpl>()
        {
            // Custom effects present
            let mut out = Vec::new();
            if let Some(potion_id) = pc.potion_id {
                // Map potion id to generated Potion if possible
                macro_rules! try_push_potion {
                    ($p:expr) => {
                        if $p.id as i32 == potion_id {
                            for e in $p.effects {
                                out.push((
                                    e.effect_type,
                                    e.duration,
                                    e.amplifier,
                                    e.ambient,
                                    e.show_particles,
                                    e.show_icon,
                                ));
                            }
                        }
                    };
                }
                try_push_potion!(rocketmc_data::potion::Potion::AWKWARD);
                try_push_potion!(rocketmc_data::potion::Potion::FIRE_RESISTANCE);
                try_push_potion!(rocketmc_data::potion::Potion::HARMING);
                try_push_potion!(rocketmc_data::potion::Potion::HEALING);
                try_push_potion!(rocketmc_data::potion::Potion::INFESTED);
                try_push_potion!(rocketmc_data::potion::Potion::INVISIBILITY);
                try_push_potion!(rocketmc_data::potion::Potion::LEAPING);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_FIRE_RESISTANCE);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_INVISIBILITY);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_LEAPING);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_NIGHT_VISION);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_POISON);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_REGENERATION);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_SLOW_FALLING);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_SLOWNESS);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_STRENGTH);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_SWIFTNESS);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_TURTLE_MASTER);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_WATER_BREATHING);
                try_push_potion!(rocketmc_data::potion::Potion::LONG_WEAKNESS);
                try_push_potion!(rocketmc_data::potion::Potion::LUCK);
                try_push_potion!(rocketmc_data::potion::Potion::MUNDANE);
                try_push_potion!(rocketmc_data::potion::Potion::NIGHT_VISION);
                try_push_potion!(rocketmc_data::potion::Potion::OOZING);
                try_push_potion!(rocketmc_data::potion::Potion::POISON);
                try_push_potion!(rocketmc_data::potion::Potion::REGENERATION);
                try_push_potion!(rocketmc_data::potion::Potion::SLOW_FALLING);
                try_push_potion!(rocketmc_data::potion::Potion::SLOWNESS);
                try_push_potion!(rocketmc_data::potion::Potion::STRENGTH);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_HARMING);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_HEALING);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_LEAPING);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_POISON);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_REGENERATION);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_SLOWNESS);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_STRENGTH);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_SWIFTNESS);
                try_push_potion!(rocketmc_data::potion::Potion::STRONG_TURTLE_MASTER);
                try_push_potion!(rocketmc_data::potion::Potion::SWIFTNESS);
                try_push_potion!(rocketmc_data::potion::Potion::THICK);
                try_push_potion!(rocketmc_data::potion::Potion::TURTLE_MASTER);
                try_push_potion!(rocketmc_data::potion::Potion::WATER);
                try_push_potion!(rocketmc_data::potion::Potion::WATER_BREATHING);
                try_push_potion!(rocketmc_data::potion::Potion::WEAKNESS);
                try_push_potion!(rocketmc_data::potion::Potion::WEAVING);
                try_push_potion!(rocketmc_data::potion::Potion::WIND_CHARGED);
            }

            // Custom effects appended
            for ce in &pc.custom_effects {
                if let Some(se) = StatusEffect::from_minecraft_name(&ce.effect_id) {
                    out.push((
                        se,
                        ce.duration,
                        ce.amplifier as u8,
                        ce.ambient,
                        ce.show_particles,
                        ce.show_icon,
                    ));
                }
            }

            return out;
        }

        Vec::new()
    }

    /// Apply instant or duration effects to a target living entity.
    pub fn apply_effects_to(
        target: &LivingEntity,
        effects: Vec<(&'static StatusEffect, i32, u8, bool, bool, bool)>,
        scale: f32,
        source: PotionApplicationSource,
        effect_source: Option<EffectSource<'_>>,
    ) {
        for (effect_type, duration, amplifier, ambient, show_particles, show_icon) in effects {
            // Like vanilla, instant effects are applied once and never added to the active
            // effects, where they would linger.
            if !target.apply_instant_effect(
                effect_type,
                amplifier,
                source.instant_scale(scale).map(f64::from),
                effect_source,
            ) {
                // Duration scaling; -1 is an infinite duration and passes through.
                let dur = if duration == -1 {
                    -1
                } else if let Some(scaled) = source.scaled_duration(duration, scale) {
                    scaled
                } else {
                    // Splash potions apply nothing when the scaled duration
                    // would be a second or less.
                    continue;
                };
                let eff = rocketmc_data::potion::Effect {
                    effect_type,
                    duration: dur,
                    amplifier,
                    ambient,
                    show_particles,
                    show_icon,
                    blend: false,
                };
                target.add_effect(eff);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PotionApplicationSource;
    use rocketmc_data::data_component_impl::PotionDurationScaleImpl;
    use rocketmc_data::item::Item;
    use rocketmc_data::item_stack::ItemStack;

    #[test]
    fn tipped_arrow_scale_shortens_duration_without_reducing_instant_potency() {
        let tipped_arrow = ItemStack::new(1, &Item::TIPPED_ARROW);
        let scale = tipped_arrow
            .get_data_component::<PotionDurationScaleImpl>()
            .expect("tipped arrows should define a potion duration scale")
            .scale;

        assert_eq!(
            PotionApplicationSource::Arrow.scaled_duration(160, scale),
            Some(20)
        );
        assert_eq!(PotionApplicationSource::Arrow.instant_scale(scale), None);
    }

    #[test]
    fn splash_scale_rounds_half_up_and_skips_short_durations() {
        // Vanilla rounds (scale * duration + 0.5) and applies nothing when the
        // result is a second or less.
        assert_eq!(
            PotionApplicationSource::Splash.scaled_duration(3600, 0.5),
            Some(1800)
        );
        assert_eq!(
            PotionApplicationSource::Splash.scaled_duration(41, 0.5),
            Some(21)
        );
        assert_eq!(
            PotionApplicationSource::Splash.scaled_duration(40, 0.5),
            None
        );
        assert_eq!(
            PotionApplicationSource::Splash.scaled_duration(3600, 0.1),
            Some(360)
        );
    }

    #[test]
    fn area_effect_cloud_scale_is_fixed_not_distance_scaled() {
        // A cloud applies quarter durations and half instant potency wherever
        // the entity stands.
        assert_eq!(
            PotionApplicationSource::AreaEffectCloud.scaled_duration(3600, 1.0),
            Some(900)
        );
        assert_eq!(
            PotionApplicationSource::AreaEffectCloud.scaled_duration(3600, 0.1),
            Some(900)
        );
        assert_eq!(
            PotionApplicationSource::AreaEffectCloud.instant_scale(0.1),
            Some(0.5)
        );
    }

    #[test]
    fn drinking_applies_exact_durations() {
        assert_eq!(
            PotionApplicationSource::Normal.scaled_duration(3600, 1.0),
            Some(3600)
        );
        assert_eq!(
            PotionApplicationSource::Normal.instant_scale(1.0),
            Some(1.0)
        );
    }
}
