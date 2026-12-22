//! Warden anger bookkeeping — vanilla `WardenAngerManager`.
//!
//! Unlike the generic single-target persistent-anger model in
//! [`crate::entity::mob::neutral`], the warden tracks an anger **level**
//! (0..150) per offender simultaneously. The warden becomes hostile toward
//! the entity with the highest level once it reaches the hostility threshold.
//!
//! Anger sources (vanilla wiki, Java Edition):
//! - direct attack on the warden: +100
//! - direct contact (warden's own melee hit): +35, 1 s cooldown
//! - vibration (non-projectile origin): +35, 2 s cooldown
//! - vibration (projectile origin): +10, 2 s cooldown
//! - nearest mob found after a sniff: +35
//! - first time a target reaches the hostility threshold: +20
//!
//! Anger decays at 1 per second and is capped at 150.

use std::sync::{
    Mutex,
    atomic::{AtomicI32, AtomicI64, Ordering},
};

use rocketmc_nbt::compound::NbtCompound;
use rocketmc_nbt::tag::NbtTag;
use rustc_hash::FxHashMap;
use uuid::Uuid;

use crate::world::World;

/// Fires the already-registered [`crate::plugin::api::events::entity::
/// warden_anger_change::WardenAngerChangeEvent`] plugin event. Skipped when
/// the offender entity is no longer resolvable in the world.
pub fn fire_anger_change(world: &World, warden_id: i32, offender: Uuid, old: i32, new: i32) {
    let target_id = world
        .entities
        .load()
        .iter()
        .find(|candidate| candidate.get_entity().entity_uuid == offender)
        .map(|candidate| candidate.get_entity().entity_id);
    let Some(target_id) = target_id else {
        return;
    };
    if let Some(server) = world.server.upgrade() {
        let mut event =
            crate::plugin::api::events::entity::warden_anger_change::WardenAngerChangeEvent {
                entity_id: warden_id,
                target_id,
                old_anger: old,
                new_anger: new,
                cancelled: false,
            };
        server.plugin_manager.fire_blocking(&server, &mut event);
    }
}

/// Anger level at which the warden becomes hostile toward that entity.
pub const ANGER_HOSTILE_THRESHOLD: i32 = 80;
/// Hard cap for any single anger entry.
pub const ANGER_MAXIMUM: i32 = 150;
/// Anger added when an entity directly attacks the warden.
pub const ANGER_ATTACK_INCREASE: i32 = 100;
/// Anger added on direct contact (the warden's own melee hit).
pub const ANGER_CONTACT_INCREASE: i32 = 35;
/// Anger added for a non-projectile vibration.
pub const ANGER_VIBRATION_INCREASE: i32 = 35;
/// Anger added for a vibration originating from a projectile.
pub const ANGER_PROJECTILE_VIBRATION_INCREASE: i32 = 10;
/// Anger added to the nearest mob found after a sniff.
pub const ANGER_SNIFF_INCREASE: i32 = 35;
/// Bonus anger the first time a target reaches the hostility threshold.
pub const ANGER_HOSTILE_REACHED_BONUS: i32 = 20;
/// Anger is decayed by 1 every `ANGER_DECAY_INTERVAL` game ticks (1 / second).
const ANGER_DECAY_INTERVAL: i32 = 20;
/// Vanilla cooldowns: 1 s for contact, 2 s for vibrations (world-age based).
const CONTACT_COOLDOWN_TICKS: i64 = 20;
const VIBRATION_COOLDOWN_TICKS: i64 = 40;

pub struct WardenAngerManager {
    /// Per-offender anger level, vanilla `WardenAngerManager.entries`.
    anger: Mutex<FxHashMap<Uuid, i32>>,
    /// Shared 2-second vibration anger cooldown (world age).
    last_vibration_anger: AtomicI64,
    /// Shared 1-second contact anger cooldown (world age).
    last_contact_anger: AtomicI64,
    /// Counter for the 1-per-second decay pass.
    decay_counter: AtomicI32,
    /// The offender currently at hostility level, so the "+20 on reaching
    /// hostile" bonus only fires once per target.
    hostile_target: Mutex<Option<Uuid>>,
}

impl Default for WardenAngerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WardenAngerManager {
    #[must_use]
    pub fn new() -> Self {
        Self {
            anger: Mutex::new(FxHashMap::default()),
            last_vibration_anger: AtomicI64::new(0),
            last_contact_anger: AtomicI64::new(0),
            decay_counter: AtomicI32::new(0),
            hostile_target: Mutex::new(None),
        }
    }

    /// Raw increase without cooldown gating. Returns `(old, new)`.
    fn increase(&self, offender: Uuid, amount: i32) -> (i32, i32) {
        let mut anger = self
            .anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let old = *anger.get(&offender).unwrap_or(&0);
        let new = (old + amount).clamp(0, ANGER_MAXIMUM);
        anger.insert(offender, new);
        (old, new)
    }

    /// Adds anger for a direct attack on the warden (no cooldown in vanilla).
    pub fn increase_anger_at_attack(&self, offender: Uuid) -> (i32, i32) {
        self.increase(offender, ANGER_ATTACK_INCREASE)
    }

    /// Adds contact anger, gated by the 1-second cooldown.
    pub fn increase_anger_at_contact(&self, world: &World, offender: Uuid) -> Option<(i32, i32)> {
        let age = world.get_world_age();
        let last = self.last_contact_anger.load(Ordering::Relaxed);
        if age - last < CONTACT_COOLDOWN_TICKS {
            return None;
        }
        self.last_contact_anger.store(age, Ordering::Relaxed);
        Some(self.increase(offender, ANGER_CONTACT_INCREASE))
    }

    /// Adds vibration anger. `projectile_origin` applies vanilla's reduced
    /// projectile amount; both share the 2-second cooldown.
    pub fn increase_anger_at_vibration(
        &self,
        world: &World,
        offender: Uuid,
        projectile_origin: bool,
    ) -> Option<(i32, i32)> {
        let age = world.get_world_age();
        let last = self.last_vibration_anger.load(Ordering::Relaxed);
        if age - last < VIBRATION_COOLDOWN_TICKS {
            return None;
        }
        self.last_vibration_anger.store(age, Ordering::Relaxed);
        let amount = if projectile_origin {
            ANGER_PROJECTILE_VIBRATION_INCREASE
        } else {
            ANGER_VIBRATION_INCREASE
        };
        Some(self.increase(offender, amount))
    }

    /// Adds anger for the nearest mob found after a sniff.
    pub fn increase_anger_at_sniff(&self, offender: Uuid) -> (i32, i32) {
        self.increase(offender, ANGER_SNIFF_INCREASE)
    }

    /// Applies the one-time +20 bonus the first time a target reaches the
    /// hostility threshold. Returns the final level.
    pub fn on_reached_hostility(&self, offender: Uuid) -> i32 {
        let mut hostile = self
            .hostile_target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *hostile == Some(offender) {
            return self.get_anger(&offender);
        }
        *hostile = Some(offender);
        self.increase(offender, ANGER_HOSTILE_REACHED_BONUS).1
    }

    pub fn get_anger(&self, offender: &Uuid) -> i32 {
        self.anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(offender)
            .copied()
            .unwrap_or(0)
    }

    /// Whether the warden is hostile toward this offender (>= threshold).
    pub fn is_angry_at(&self, offender: &Uuid) -> bool {
        self.get_anger(offender) >= ANGER_HOSTILE_THRESHOLD
    }

    /// Highest anger value over all offenders (vanilla `AngerManagement.getActiveAnger`).
    pub fn max_anger(&self) -> i32 {
        self.anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .copied()
            .max()
            .unwrap_or(0)
    }

    /// Vanilla `AngerLevel` thresholds: calm below 40, agitated from 40, angry from 80.
    pub const ANGER_AGITATED_THRESHOLD: i32 = 40;

    /// Whether any entry is at or above the agitated threshold (40).
    /// Hostility and target selection remain gated at 80.
    pub fn is_agitated(&self) -> bool {
        self.anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .any(|anger| *anger >= Self::ANGER_AGITATED_THRESHOLD)
    }

    /// The most-angered offender at or above the hostility threshold.
    pub fn top_anger(&self) -> Option<(Uuid, i32)> {
        let anger = self
            .anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anger
            .iter()
            .filter(|(_, level)| **level >= ANGER_HOSTILE_THRESHOLD)
            .max_by_key(|(_, level)| **level)
            .map(|(uuid, level)| (*uuid, *level))
    }

    /// Removes all anger below the hostility threshold (used when the warden
    /// needs to drop grudges it can no longer act on).
    pub fn retain_active(&self) {
        let mut anger = self
            .anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anger.retain(|_, level| *level >= ANGER_HOSTILE_THRESHOLD);
        let mut hostile = self
            .hostile_target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if hostile.is_some_and(|target| !anger.contains_key(&target)) {
            *hostile = None;
        }
    }

    /// Clears one offender (target died / switched gamemode / changed world).
    pub fn clear_anger_at(&self, offender: &Uuid) {
        self.anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(offender);
        let mut hostile = self
            .hostile_target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *hostile == Some(*offender) {
            *hostile = None;
        }
    }

    /// Vanilla decay: every entry loses 1 anger per second.
    pub fn tick(&self) {
        let counter = self.decay_counter.fetch_add(1, Ordering::Relaxed) + 1;
        if counter % ANGER_DECAY_INTERVAL != 0 {
            return;
        }
        let mut anger = self
            .anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anger.retain(|_, level| {
            *level -= 1;
            *level > 0
        });
        let mut hostile = self
            .hostile_target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if hostile.is_some_and(|target| {
            anger
                .get(&target)
                .is_none_or(|level| *level < ANGER_HOSTILE_THRESHOLD)
        }) {
            *hostile = None;
        }
    }

    pub fn clear(&self) {
        self.anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        *self
            .hostile_target
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// Persists like vanilla `WardenAngerManager`:
    /// `Anger: { entries: [ { Source: int-array uuid, Anger: i32 }, ... ] }`.
    pub fn write_nbt(&self, nbt: &mut NbtCompound) {
        let anger = self
            .anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if anger.is_empty() {
            return;
        }
        let mut entries = Vec::new();
        for (uuid, level) in anger.iter() {
            let mut entry = NbtCompound::new();
            let (u1, u2) = uuid.as_u64_pair();
            let uuid_array = vec![(u1 >> 32) as i32, u1 as i32, (u2 >> 32) as i32, u2 as i32];
            entry.put("Source", NbtTag::IntArray(uuid_array));
            entry.put_int("Anger", *level);
            entries.push(NbtTag::Compound(entry));
        }
        let mut root = NbtCompound::new();
        root.put("entries", NbtTag::List(entries));
        nbt.put("Anger", NbtTag::Compound(root));
    }

    pub fn read_nbt(&self, nbt: &NbtCompound) {
        let Some(root) = nbt.get_compound("Anger") else {
            return;
        };
        let Some(list) = root.get_list("entries") else {
            return;
        };
        let mut anger = self
            .anger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anger.clear();
        for tag in list {
            let Some(entry) = tag.extract_compound() else {
                continue;
            };
            let source = entry.get_int_array("Source").and_then(|uuid_array| {
                let [a, b, c, d] = uuid_array else {
                    return None;
                };
                Some(Uuid::from_u128(
                    (*a as u32 as u128) << 96
                        | (*b as u32 as u128) << 64
                        | (*c as u32 as u128) << 32
                        | (*d as u32 as u128),
                ))
            });
            let Some(source) = source else {
                continue;
            };
            let level = entry.get_int("Anger").unwrap_or(0).clamp(0, ANGER_MAXIMUM);
            anger.insert(source, level);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ANGER_HOSTILE_THRESHOLD, ANGER_MAXIMUM, WardenAngerManager};
    use uuid::Uuid;

    #[test]
    fn agitated_threshold_is_40_and_hostility_threshold_remains_80() {
        let manager = WardenAngerManager::new();
        let offender = Uuid::new_v4();

        manager.increase(offender, 39);
        assert!(!manager.is_agitated());
        assert!(!manager.is_angry_at(&offender));

        manager.increase(offender, 1);
        assert!(manager.is_agitated());
        assert!(!manager.is_angry_at(&offender));
        assert!(manager.top_anger().is_none());

        manager.increase(offender, ANGER_HOSTILE_THRESHOLD - 40);
        assert!(manager.is_angry_at(&offender));
        assert_eq!(
            manager.top_anger(),
            Some((offender, ANGER_HOSTILE_THRESHOLD))
        );
    }

    #[test]
    fn anger_decay_happens_once_per_twenty_ticks() {
        let manager = WardenAngerManager::new();
        let offender = Uuid::new_v4();
        manager.increase(offender, 50);

        for _ in 0..19 {
            manager.tick();
        }
        assert_eq!(manager.get_anger(&offender), 50);

        manager.tick();
        assert_eq!(manager.get_anger(&offender), 49);

        for _ in 0..20 {
            manager.tick();
        }
        assert_eq!(manager.get_anger(&offender), 48);
    }

    #[test]
    fn anger_is_capped_at_150() {
        let manager = WardenAngerManager::new();
        let offender = Uuid::new_v4();
        manager.increase(offender, ANGER_MAXIMUM + 20);
        assert_eq!(manager.get_anger(&offender), ANGER_MAXIMUM);
    }
}
