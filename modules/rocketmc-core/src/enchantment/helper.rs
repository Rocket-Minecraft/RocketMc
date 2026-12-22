use crate::enchantment::effects::EnchantmentEntityEffectExt;
use crate::entity::Entity;
use crate::entity::projectile::arrow::ArrowEntity;
use rocketmc_data::data_component_impl::EnchantmentsImpl;
use rocketmc_data::enchantment::{Enchantment, EnchantmentEntityEffect, EnchantmentTarget};
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;

/// Data-driven helper for enchantment effects matching vanilla `EnchantmentHelper`.
pub struct EnchantmentHelper;

impl EnchantmentHelper {
    /// Returns the highest level on equipment slots allowed by the enchantment.
    #[must_use]
    pub fn get_enchantment_level(
        enchantment: &'static Enchantment,
        caller: &dyn crate::entity::EntityBase,
    ) -> i32 {
        use crate::entity::living::attribute_modifier_slot_matches;
        use rocketmc_data::data_component_impl::EquipmentSlot;
        use rocketmc_inventory::Inventory;
        let Some(living) = caller.get_living_entity() else {
            return 0;
        };
        let level = |slot: &EquipmentSlot, stack: &ItemStack| {
            if !stack.is_empty()
                && enchantment
                    .slots
                    .iter()
                    .any(|group| attribute_modifier_slot_matches(group, slot))
            {
                stack.get_enchantment_level(enchantment)
            } else {
                0
            }
        };
        caller.get_player().map_or_else(
            || {
                living
                    .entity_equipment
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .equipment
                    .iter()
                    .map(|(slot, stack)| level(slot, stack))
                    .max()
                    .unwrap_or(0)
            },
            |player| {
                let main_hand = level(&EquipmentSlot::MAIN_HAND, &living.held_item(caller));
                player
                    .inventory
                    .equipment_slots
                    .iter()
                    .map(|(index, slot)| level(slot, &player.inventory.get_stack(*index)))
                    .max()
                    .unwrap_or(0)
                    .max(main_hand)
            },
        )
    }

    /// Iterates through enchantments on an item stack, matching vanilla `runIterationOnItem`.
    pub fn run_iteration_on_item<F>(item_stack: &ItemStack, mut visitor: F)
    where
        F: FnMut(&'static Enchantment, i32),
    {
        if let Some(enchantments) = item_stack.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                visitor(enchantment, *level);
            }
        }
    }

    /// Applies projectile-spawned enchantment effects (e.g. Flame ignites the projectile for 100s).
    pub fn on_projectile_spawned(
        weapon: &ItemStack,
        projectile_entity: &Entity,
        arrow: Option<&ArrowEntity>,
    ) {
        let world = projectile_entity.world.load_full();
        Self::run_iteration_on_item(weapon, |enchantment, level| {
            for conditional_effect in enchantment.effects.projectile_spawned {
                conditional_effect.effect.apply(
                    &world,
                    level,
                    None,
                    Some(projectile_entity),
                    projectile_entity.pos.load(),
                );
                if let EnchantmentEntityEffect::Ignite { .. } = &conditional_effect.effect
                    && let Some(arrow) = arrow
                {
                    arrow.set_flame(true);
                }
            }
        });
    }

    /// Applies the attacker's-weapon post-attack enchantment effects after a
    /// successful hit, mirroring vanilla `EnchantmentHelper.onPostAttack`.
    ///
    /// * `Fire Aspect` (enchanted=Attacker, affected=Victim) ignites the victim.
    /// * `Wind Burst` (enchanted=Attacker, affected=Attacker) creates a
    ///   wind-charge-style burst centred on the ATTACKER's position (vanilla
    ///   applies an effect at the position of the entity it affects) — but
    ///   only on a mace SMASH attack (vanilla gates the effect behind a
    ///   fall-distance requirement that the generated enchantment data does
    ///   not carry): no damage, no block destruction, level-scaled knockback.
    ///   Centred on the attacker's feet the launch points straight up at full
    ///   strength (vanilla radius 3.5, knockback ×1.2 / ×1.75 / ×2.2), while
    ///   the victim, a few blocks away, only receives the distance-attenuated
    ///   share.
    pub fn on_post_attack(
        attacker: &dyn crate::entity::EntityBase,
        victim: &Entity,
        weapon: &ItemStack,
        smash_attack: bool,
    ) {
        let world = victim.world.load_full();
        let attacker_entity = attacker.get_entity();
        let attacker_pos = attacker_entity.pos.load();
        Self::run_iteration_on_item(weapon, |enchantment, level| {
            for targeted_effect in enchantment.get_post_attack_effects() {
                match (targeted_effect.enchanted, targeted_effect.affected) {
                    (Some(EnchantmentTarget::Attacker), Some(EnchantmentTarget::Victim)) => {
                        if let EnchantmentEntityEffect::Ignite { duration } =
                            &targeted_effect.effect
                        {
                            crate::entity::EntityBase::set_on_fire_from(
                                victim,
                                (duration.calculate(level) * 20.0) as u32,
                                Some(crate::entity::CombustSource::Entity(
                                    attacker_entity.entity_id,
                                )),
                            );
                        }
                    }
                    (Some(EnchantmentTarget::Attacker), Some(EnchantmentTarget::Attacker))
                        if smash_attack =>
                    {
                        // Vanilla applies the effect to the AFFECTED entity (the
                        // attacker) at that entity's own position, so the burst
                        // is centred on the attacker's feet: full-strength
                        // straight-up launch for the attacker, attenuated
                        // knockback for the victim and bystanders.
                        // `owner` is only used by effects that target players;
                        // the explode effect ignores it.
                        targeted_effect.effect.apply(
                            &world,
                            level,
                            None,
                            Some(attacker_entity),
                            attacker_pos,
                        );
                    }
                    _ => {}
                }
            }
        });
    }

    /// Applies the victim-armor post-attack enchantment effects to the attacker,
    /// mirroring vanilla `EnchantmentHelper.onPostHurt` (Thorns).
    ///
    /// The enchantment data model carries no `requirements`, so the vanilla
    /// Thorns `random_chance` gate (15% per level, cf. the vanilla
    /// `thorns.json` `requirements`) is encoded here explicitly. Thorns damage
    /// runs through `damage_with_context`, so plugin events, immunity frames,
    /// armor and knockback resistance all apply to it.
    pub fn on_post_hurt(
        victim: &dyn crate::entity::EntityBase,
        attacker: &dyn crate::entity::EntityBase,
    ) {
        let Some(victim_living) = victim.get_living_entity() else {
            return;
        };
        if attacker.get_living_entity().is_none() {
            return;
        }

        let armor_slots = [
            rocketmc_data::data_component_impl::EquipmentSlot::HEAD,
            rocketmc_data::data_component_impl::EquipmentSlot::CHEST,
            rocketmc_data::data_component_impl::EquipmentSlot::LEGS,
            rocketmc_data::data_component_impl::EquipmentSlot::FEET,
        ];
        for slot in armor_slots {
            let stack = victim_living
                .entity_equipment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(&slot);
            if stack.is_empty() {
                continue;
            }
            let Some(enchantments) = stack.get_data_component::<EnchantmentsImpl>() else {
                continue;
            };
            for (enchantment, level) in enchantments.enchantment.iter() {
                for targeted_effect in enchantment.get_post_attack_effects() {
                    if targeted_effect.enchanted != Some(EnchantmentTarget::Victim)
                        || targeted_effect.affected != Some(EnchantmentTarget::Attacker)
                    {
                        continue;
                    }
                    // Vanilla Thorns requirement: a `random_chance` of 15% per
                    // level (`linear` base 0.15, per_level_above_first 0.15).
                    if **enchantment == Enchantment::THORNS
                        && rand::random::<f32>() >= 0.15 * *level as f32
                    {
                        continue;
                    }
                    Self::apply_post_hurt_effect(
                        &targeted_effect.effect,
                        *level,
                        victim,
                        victim_living,
                        attacker,
                        &slot,
                    );
                }
            }
        }
    }

    /// One effect of [`Self::on_post_hurt`]; recurses through `AllOf`.
    fn apply_post_hurt_effect(
        effect: &EnchantmentEntityEffect,
        level: i32,
        victim: &dyn crate::entity::EntityBase,
        victim_living: &crate::entity::living::LivingEntity,
        attacker: &dyn crate::entity::EntityBase,
        slot: &rocketmc_data::data_component_impl::EquipmentSlot,
    ) {
        use rocketmc_data::damage::DamageType;

        match effect {
            EnchantmentEntityEffect::AllOf(effects) => {
                for effect in *effects {
                    Self::apply_post_hurt_effect(
                        effect,
                        level,
                        victim,
                        victim_living,
                        attacker,
                        slot,
                    );
                }
            }
            EnchantmentEntityEffect::DamageEntity {
                min_damage,
                max_damage,
                damage_type,
            } => {
                let min = min_damage.calculate(level);
                let max = max_damage.calculate(level);
                let damage = if max <= min {
                    min
                } else {
                    rand::random::<f32>().mul_add(max - min, min)
                };
                let damage_type = damage_type.unwrap_or(&DamageType::THORNS);
                // The wearer is the damage source, like vanilla.
                attacker.damage_with_context(
                    attacker,
                    damage,
                    *damage_type,
                    None,
                    Some(victim),
                    Some(victim),
                );
            }
            EnchantmentEntityEffect::ChangeItemDamage { amount } => {
                // Damage the enchanted armor piece itself; vanilla Thorns
                // costs the armor 2 durability. `do_hurt_equipment` divides
                // the incoming damage by 4 for the durability cost.
                let durability = amount.calculate(level).max(1.0);
                victim_living.do_hurt_equipment(
                    victim,
                    DamageType::THORNS,
                    durability * 4.0,
                    std::slice::from_ref(slot),
                );
            }
            _ => {}
        }
    }

    /// Computes projectile spread angle using data-driven projectile spread effects.
    #[must_use]
    pub fn process_projectile_spread(weapon: &ItemStack, base_spread: f32) -> f32 {
        let mut spread = base_spread;
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_projectile_spread(*level, &mut spread);
            }
        }
        spread
    }

    /// Computes projectile count using data-driven projectile count effects.
    #[must_use]
    pub fn process_projectile_count(weapon: &ItemStack, base_count: usize) -> usize {
        let mut count = base_count as f32;
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_projectile_count(*level, &mut count);
            }
        }
        count as usize
    }

    /// Computes projectile piercing level using data-driven piercing effects.
    #[must_use]
    pub fn process_projectile_piercing(weapon: &ItemStack, base_piercing: u8) -> u8 {
        let mut piercing = f32::from(base_piercing);
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_piercing_count(*level, &mut piercing);
            }
        }
        piercing as u8
    }

    /// Computes ammo use using data-driven ammo use effects (e.g. Infinity).
    #[must_use]
    pub fn process_ammo_use(weapon: &ItemStack, projectile: &ItemStack, base_ammo: i32) -> i32 {
        let mut ammo = base_ammo as f32;
        if projectile.item.id == Item::ARROW.id
            && let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>()
        {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_ammo_count(*level, &mut ammo);
            }
        }
        ammo as i32
    }

    /// Modifies damage using data-driven damage effects (e.g. Power / Sharpness).
    #[must_use]
    pub fn modify_damage(weapon: &ItemStack, base_damage: f64) -> f64 {
        let mut damage = base_damage;
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_damage(*level, &mut damage);
            }
        }
        damage
    }

    /// Modifies smash / fall-based damage using data-driven effects (e.g. Density).
    #[must_use]
    pub fn modify_fall_based_damage(weapon: &ItemStack, base_damage: f64) -> f64 {
        let mut damage = base_damage;
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_fall_based_damage(*level, &mut damage);
            }
        }
        damage
    }

    /// Modifies knockback using data-driven knockback effects (e.g. Punch / Knockback).
    #[must_use]
    pub fn modify_knockback(weapon: &ItemStack, base_knockback: f32) -> f32 {
        let mut knockback = base_knockback;
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_knockback(*level, &mut knockback);
            }
        }
        knockback
    }

    /// Modifies armor effectiveness using data-driven effects (e.g. Breach).
    #[must_use]
    pub fn modify_armor_effectiveness(weapon: &ItemStack, base_effectiveness: f32) -> f32 {
        let mut effectiveness = base_effectiveness;
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_armor_effectiveness(*level, &mut effectiveness);
            }
        }
        effectiveness
    }

    /// Modifies crossbow charge time using data-driven charge time effects (e.g. Quick Charge).
    #[must_use]
    pub fn modify_crossbow_charge_time(weapon: &ItemStack, base_ticks: i32) -> i32 {
        let mut charge_time = base_ticks as f32;
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                let mut change_sec = 0.0f32;
                enchantment.modify_crossbow_charge_time(*level, &mut change_sec);
                charge_time += change_sec * 20.0;
            }
        }
        (charge_time as i32).max(0)
    }

    /// Modifies durability change using data-driven item damage effects (e.g. Unbreaking).
    #[must_use]
    pub fn modify_durability_change(item: &ItemStack, base_change: f32) -> f32 {
        let mut change = base_change;
        if let Some(enchantments) = item.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                for effect in enchantment.effects.item_damage {
                    change = effect.effect.process(*level, change);
                }
            }
        }
        change
    }

    /// Modifies block experience using data-driven block experience effects (e.g. Fortune).
    #[must_use]
    pub fn modify_block_experience(tool: &ItemStack, base_xp: i32) -> i32 {
        let mut xp = base_xp as f32;
        if let Some(enchantments) = tool.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_block_experience(*level, &mut xp);
            }
        }
        (xp as i32).max(0)
    }

    /// Modifies mob experience using data-driven mob experience effects (e.g. Looting).
    #[must_use]
    pub fn modify_mob_experience(weapon: &ItemStack, base_xp: i32) -> i32 {
        let mut xp = base_xp as f32;
        if let Some(enchantments) = weapon.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_mob_experience(*level, &mut xp);
            }
        }
        (xp as i32).max(0)
    }

    /// Modifies durability to repair from experience using data-driven effects (e.g. Mending).
    #[must_use]
    pub fn modify_durability_to_repair_from_xp(item: &ItemStack, base_repair: f32) -> f32 {
        let mut repair = base_repair;
        if let Some(enchantments) = item.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_durability_to_repair_from_xp(*level, &mut repair);
            }
        }
        repair
    }

    /// Modifies trident return acceleration using data-driven effects (e.g. Loyalty).
    #[must_use]
    pub fn modify_trident_return_acceleration(trident: &ItemStack, base_accel: f32) -> f32 {
        let mut accel = base_accel;
        if let Some(enchantments) = trident.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_trident_return_to_owner_acceleration(*level, &mut accel);
            }
        }
        accel
    }

    /// Modifies trident spin attack strength using data-driven effects (e.g. Riptide).
    #[must_use]
    pub fn modify_trident_spin_attack_strength(trident: &ItemStack, base_strength: f32) -> f32 {
        let mut strength = base_strength;
        if let Some(enchantments) = trident.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_trident_spin_attack_strength(*level, &mut strength);
            }
        }
        strength
    }

    /// Modifies fishing time reduction using data-driven effects (e.g. Lure).
    #[must_use]
    pub fn modify_fishing_time_reduction(rod: &ItemStack, base_reduction: f32) -> f32 {
        let mut reduction = base_reduction;
        if let Some(enchantments) = rod.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_fishing_time_reduction(*level, &mut reduction);
            }
        }
        reduction
    }

    /// Modifies fishing luck bonus using data-driven effects (e.g. Luck of the Sea).
    #[must_use]
    pub fn modify_fishing_luck_bonus(rod: &ItemStack, base_luck: f32) -> f32 {
        let mut luck = base_luck;
        if let Some(enchantments) = rod.get_data_component::<EnchantmentsImpl>() {
            for (enchantment, level) in enchantments.enchantment.iter() {
                enchantment.modify_fishing_luck_bonus(*level, &mut luck);
            }
        }
        luck
    }

    /// Modifies damage protection across equipped armor items.
    #[must_use]
    pub fn modify_damage_protection<'a>(
        armor_items: impl IntoIterator<Item = &'a ItemStack>,
        base_protection: f32,
    ) -> f32 {
        let mut protection = base_protection;
        for item in armor_items {
            if let Some(enchantments) = item.get_data_component::<EnchantmentsImpl>() {
                for (enchantment, level) in enchantments.enchantment.iter() {
                    for effect in enchantment.effects.damage_protection {
                        protection = effect.effect.process(*level, protection);
                    }
                }
            }
        }
        protection
    }

    /// Applies location-changed enchantment effects (e.g. Frost Walker replacing water with frosted ice).
    pub fn on_location_changed(
        entity: &Entity,
        item: &ItemStack,
        position: rocketmc_util::math::vector3::Vector3<f64>,
    ) {
        let world = entity.world.load_full();
        Self::run_iteration_on_item(item, |enchantment, level| {
            for conditional_effect in enchantment.effects.location_changed {
                conditional_effect
                    .effect
                    .apply(&world, level, None, Some(entity), position);
            }
        });
    }

    /// Applies hit-block enchantment effects.
    pub fn on_hit_block(
        weapon: &ItemStack,
        projectile_entity: &Entity,
        position: rocketmc_util::math::vector3::Vector3<f64>,
    ) {
        let world = projectile_entity.world.load_full();
        Self::run_iteration_on_item(weapon, |enchantment, level| {
            for conditional_effect in enchantment.effects.hit_block {
                conditional_effect.effect.apply(
                    &world,
                    level,
                    None,
                    Some(projectile_entity),
                    position,
                );
            }
        });
    }
}
