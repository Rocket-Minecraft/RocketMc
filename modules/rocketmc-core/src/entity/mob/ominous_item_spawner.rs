use std::sync::{
    Arc, Mutex,
    atomic::{AtomicI32, Ordering},
};

use rand::RngExt;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::codec::item_stack_seralizer::ItemStackSerializer;
use rocketmc_util::math::vector3::Vector3;

use crate::entity::{
    Entity, EntityBase,
    item::ItemEntity,
    mob::{Mob, MobEntity},
};

const MIN_COUNTDOWN: i32 = 60;
const MAX_COUNTDOWN: i32 = 120;
const ABOUT_TO_EJECT_TICKS: i32 = 36;

#[cfg(test)]
#[must_use]
const fn countdown_in_range(ticks: i32) -> bool {
    ticks >= MIN_COUNTDOWN && ticks <= MAX_COUNTDOWN
}

/// The short-lived display/ejection entity used by ominous trial spawners.
pub struct OminousItemSpawnerEntity {
    pub mob_entity: MobEntity,
    countdown: AtomicI32,
    displayed_item: Mutex<ItemStack>,
    ejected: std::sync::atomic::AtomicBool,
}

impl OminousItemSpawnerEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let mut rng = rand::rng();
        let spawner = Self {
            mob_entity,
            countdown: AtomicI32::new(rng.random_range(MIN_COUNTDOWN..=MAX_COUNTDOWN)),
            displayed_item: Mutex::new(ItemStack::EMPTY.clone()),
            ejected: std::sync::atomic::AtomicBool::new(false),
        };
        Arc::new(spawner)
    }

    pub fn set_displayed_item(&self, item: ItemStack) {
        *self
            .displayed_item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = item.clone();
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::ominous_item_spawner::DATA_ITEM,
            ItemStackSerializer::from(item),
        );
    }

    #[must_use]
    pub fn countdown(&self) -> i32 {
        self.countdown.load(Ordering::Relaxed)
    }

    fn eject_item(&self) {
        if self.ejected.swap(true, Ordering::AcqRel) {
            return;
        }
        let entity = self.get_entity();
        let world = entity.world.load();
        let item = self
            .displayed_item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if item.is_empty() {
            entity.remove();
            return;
        }

        let angle = self.get_random().random_range(0.0..std::f64::consts::TAU);
        let velocity = Vector3::new(angle.cos() * 0.18, 0.35, angle.sin() * 0.18);
        let pos = entity.pos.load() + Vector3::new(0.0, f64::from(entity.height()) * 0.5, 0.0);
        let item_entity = Entity::new(world.clone(), pos, &EntityType::ITEM);
        let mut spawn_event = crate::plugin::api::events::entity::item_spawn::ItemSpawnEvent::new(
            item_entity.entity_id,
            pos,
            item.item.registry_key.to_string(),
        );
        if let Some(server) = world.server.upgrade() {
            server
                .plugin_manager
                .fire_blocking(&server, &mut spawn_event);
        }
        if !spawn_event.cancelled {
            let spawned = ItemEntity::new_with_velocity(item_entity, item, velocity, 10);
            world.spawn_entity_non_save(Arc::new(spawned));
        }
        world.play_sound_fine(
            Sound::BlockTrialSpawnerEjectItem,
            SoundCategory::Blocks,
            &pos,
            1.0,
            1.0,
        );
        if !entity.is_silent() {
            world.play_bedrock_level_sound("block.trial_spawner.eject_item", &pos, 0);
        }
        world.spawn_particle(
            pos,
            Vector3::new(0.2, 0.2, 0.2),
            0.02,
            12,
            Particle::OminousSpawning,
        );
        entity.remove();
    }
}

impl Mob for OminousItemSpawnerEntity {
    fn get_mob_gravity(&self) -> f64 {
        0.0
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        if self.ejected.load(Ordering::Acquire) {
            return;
        }
        let entity = self.get_entity();
        let current = self.countdown.fetch_sub(1, Ordering::AcqRel) - 1;
        if current == ABOUT_TO_EJECT_TICKS {
            let pos = entity.pos.load();
            let world = entity.world.load();
            world.play_sound_fine(
                Sound::BlockTrialSpawnerAboutToSpawnItem,
                SoundCategory::Blocks,
                &pos,
                1.0,
                1.0,
            );
            if !entity.is_silent() {
                world.play_bedrock_level_sound("block.trial_spawner.about_to_spawn_item", &pos, 0);
            }
            world.spawn_particle(
                pos,
                Vector3::new(0.25, 0.25, 0.25),
                0.015,
                8,
                Particle::OminousSpawning,
            );
        }
        if current <= 0 {
            self.eject_item();
        }
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_int("countdown", self.countdown());
        let item = self
            .displayed_item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let mut item_tag = NbtCompound::new();
        item.write_item_stack(&mut item_tag);
        nbt.put_compound("item", item_tag);
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(ticks) = nbt.get_int("countdown") {
            self.countdown.store(ticks.max(0), Ordering::Relaxed);
        }
        if let Some(item_tag) = nbt.get_compound("item")
            && let Some(item) = ItemStack::read_item_stack(item_tag)
        {
            self.set_displayed_item(item);
        }
    }

    fn mob_init_data_tracker(&self) {
        let item = self
            .displayed_item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::ominous_item_spawner::DATA_ITEM,
            ItemStackSerializer::from(item),
        );
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::ominous_item_spawner::DATA_NO_GRAVITY,
            true,
        );
    }

    fn get_ambient_sound(&self) -> Option<Sound> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{ABOUT_TO_EJECT_TICKS, MAX_COUNTDOWN, MIN_COUNTDOWN, countdown_in_range};

    #[test]
    fn ominous_spawner_countdown_is_sixty_to_one_hundred_twenty_ticks() {
        assert!(countdown_in_range(MIN_COUNTDOWN));
        assert!(countdown_in_range(MAX_COUNTDOWN));
        assert!(!countdown_in_range(MIN_COUNTDOWN - 1));
        assert!(!countdown_in_range(MAX_COUNTDOWN + 1));
    }

    #[test]
    fn ominous_spawner_warning_sound_precedes_ejection() {
        assert!(ABOUT_TO_EJECT_TICKS > 0);
        assert!(ABOUT_TO_EJECT_TICKS < MIN_COUNTDOWN);
    }
}
