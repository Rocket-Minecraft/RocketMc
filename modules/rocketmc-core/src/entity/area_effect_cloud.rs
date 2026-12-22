use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::{
    entity::{Entity, EntityBase},
    server::Server,
};
use rocketmc_data::effect::StatusEffect;
use rocketmc_util::math::boundingbox::BoundingBox;
use rocketmc_util::math::vector3::Vector3;

type EffectEntry = (&'static StatusEffect, i32, u8, bool, bool, bool);
use rocketmc_data::item_stack::ItemStack;

#[derive(Clone)]
struct ParticleMeta {
    particle_id: rocketmc_protocol::codec::var_int::VarInt,
    data: Box<[u8]>,
}

impl rocketmc_protocol::java::client::play::MetadataSerializer for ParticleMeta {
    fn write_metadata(
        &self,
        writer: &mut impl std::io::Write,
        _version: &rocketmc_util::version::JavaMinecraftVersion,
    ) -> Result<(), rocketmc_protocol::ser::WritingError> {
        use rocketmc_protocol::ser::NetworkWriteExt;
        writer.write_var_int(&self.particle_id)?;
        writer.write_slice(&self.data)
    }
}

/// The effect cloud entity that is spawned where a lingering potion lands.
pub struct AreaEffectCloudEntity {
    pub entity: Entity,
    /// Stored potion item stack (may be empty) to read effects from.
    pub item_stack: Mutex<ItemStack>,
    /// Active potion effects as tuples: (`StatusEffect`, `duration_ticks`, `amplifier`, `ambient`, `show_particles`, `show_icon`)
    pub effects: Mutex<Vec<EffectEntry>>,
    pub radius: Mutex<f32>,
    pub duration: Mutex<i32>,
    pub age: Mutex<i32>,
    /// ticks between reapplications to the same entity
    pub reapplication_delay: Mutex<i32>,
    /// map of `entity_id` -> ticks remaining until that entity can be affected again
    pub reapplication_map: Mutex<HashMap<i32, i32>>,
    /// linear radius change per tick
    pub radius_on_tick: Mutex<f32>,
    /// radius change when an entity is affected
    pub radius_on_use: Mutex<f32>,
    /// duration change (ticks) when an entity is affected
    pub duration_on_use: Mutex<i32>,
    /// ticks to wait before the cloud becomes active and applies effects (grace period)
    pub wait_time: Mutex<i32>,
    /// UUID of whoever created the cloud (e.g. the Ender Dragon for dragon
    /// breath) so instant-damage deaths credit them, not the cloud.
    pub owner_uuid: Mutex<Option<uuid::Uuid>>,
}

impl AreaEffectCloudEntity {
    #[allow(clippy::new_ret_no_self)]
    pub fn new(entity: Entity) -> Arc<dyn EntityBase> {
        entity
            .no_physics
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let cloud = Self {
            entity,
            item_stack: Mutex::new(ItemStack::new(0, &rocketmc_data::item::Item::GLASS_BOTTLE)),
            effects: Mutex::new(Vec::new()),
            radius: Mutex::new(3.0),
            duration: Mutex::new(600), // default for lingering potions
            age: Mutex::new(0),
            reapplication_delay: Mutex::new(20),
            reapplication_map: Mutex::new(HashMap::new()),
            radius_on_tick: Mutex::new(-3.0 / 600.0), // default for lingering potions
            radius_on_use: Mutex::new(0.0),
            duration_on_use: Mutex::new(0),
            wait_time: Mutex::new(20),
            owner_uuid: Mutex::new(None),
        };

        Arc::new(cloud)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create(
        entity: Entity,
        item_stack: ItemStack,
        effects_in: Vec<EffectEntry>,
        duration_in: i32,
        radius_in: f32,
        reapplication_delay_in: i32,
        wait_time_in: i32,
        radius_on_use_in: f32,
        duration_on_use_in: i32,
    ) -> Arc<dyn EntityBase> {
        Self::create_with_owner(
            entity,
            item_stack,
            effects_in,
            duration_in,
            radius_in,
            reapplication_delay_in,
            wait_time_in,
            radius_on_use_in,
            duration_on_use_in,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_with_owner(
        entity: Entity,
        item_stack: ItemStack,
        effects_in: Vec<EffectEntry>,
        duration_in: i32,
        radius_in: f32,
        reapplication_delay_in: i32,
        wait_time_in: i32,
        radius_on_use_in: f32,
        duration_on_use_in: i32,
        owner: Option<uuid::Uuid>,
    ) -> Arc<dyn EntityBase> {
        entity
            .no_physics
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let cloud = Self {
            entity,
            item_stack: Mutex::new(item_stack),
            effects: Mutex::new(effects_in),
            radius: Mutex::new(radius_in),
            duration: Mutex::new(duration_in),
            age: Mutex::new(0),
            reapplication_delay: Mutex::new(reapplication_delay_in),
            reapplication_map: Mutex::new(HashMap::new()),
            radius_on_tick: Mutex::new(-radius_in / (duration_in as f32).max(1.0)),
            radius_on_use: Mutex::new(radius_on_use_in),
            duration_on_use: Mutex::new(duration_on_use_in),
            wait_time: Mutex::new(wait_time_in),
            owner_uuid: Mutex::new(owner),
        };

        Arc::new(cloud)
    }
}

impl EntityBase for AreaEffectCloudEntity {
    fn init_data_tracker(&self) {
        // Send initial radius and particle (color) so clients render correctly
        let radius = *self
            .radius
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        // Compute particle color
        let stack = self
            .item_stack
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let effects = self
            .effects
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();

        // Use ARGB format
        let mut color: i32 = (0xFFi32 << 24) | 0x385dc6; // default water-like color

        if let Some(pc) =
            stack.get_data_component::<rocketmc_data::data_component_impl::PotionContentsImpl>()
        {
            if let Some(c) = pc.custom_color {
                color = c | (0xFFi32 << 24);
            } else if !effects.is_empty() {
                let mut r_sum = 0.0f32;
                let mut g_sum = 0.0f32;
                let mut b_sum = 0.0f32;
                let count = effects.len() as f32;
                for (eff, _, _, _, _, _) in &effects {
                    let c = eff.color;
                    r_sum += ((c >> 16) & 0xFF) as f32;
                    g_sum += ((c >> 8) & 0xFF) as f32;
                    b_sum += (c & 0xFF) as f32;
                }
                let r = (r_sum / count) as i32;
                let g = (g_sum / count) as i32;
                let b = (b_sum / count) as i32;
                color = (0xFFi32 << 24) | (r << 16) | (g << 8) | b;
            }
        } else if !effects.is_empty() {
            let mut r_sum = 0.0f32;
            let mut g_sum = 0.0f32;
            let mut b_sum = 0.0f32;
            let count = effects.len() as f32;
            for (eff, _, _, _, _, _) in &effects {
                let c = eff.color;
                r_sum += ((c >> 16) & 0xFF) as f32;
                g_sum += ((c >> 8) & 0xFF) as f32;
                b_sum += (c & 0xFF) as f32;
            }
            let r = (r_sum / count) as i32;
            let g = (g_sum / count) as i32;
            let b = (b_sum / count) as i32;
            color = (0xFFi32 << 24) | (r << 16) | (g << 8) | b;
        }

        // Build raw particle option bytes for ENTITY_EFFECT
        let data_bytes = color.to_be_bytes();

        let meta = ParticleMeta {
            particle_id: rocketmc_protocol::codec::var_int::VarInt(
                rocketmc_data::particle::Particle::EntityEffect as i32,
            ),
            data: Box::new(data_bytes),
        };

        self.entity.set_synced_data(
            rocketmc_data::tracked_data::area_effect_cloud::PARTICLE,
            meta,
        );

        self.entity.set_synced_data(
            rocketmc_data::tracked_data::area_effect_cloud::RADIUS,
            radius,
        );

        // Initial waiting flag
        let wait_time = *self
            .wait_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let is_waiting = 0 < wait_time;
        self.entity.set_synced_data(
            rocketmc_data::tracked_data::area_effect_cloud::WAITING,
            is_waiting,
        );
    }

    #[allow(clippy::too_many_lines)]
    #[allow(clippy::semicolon_outside_block)]
    fn tick(&self, _caller: &dyn EntityBase, _server: &Server) {
        // Age & duration handling. Vanilla keeps `Age` running through the wait
        // period and discards the cloud once `Age - WaitTime >= Duration`.
        let age;
        {
            let mut age_guard = self
                .age
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *age_guard += 1;
            age = *age_guard;
        }
        let duration = *self
            .duration
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let wait_time = *self
            .wait_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if duration != -1 && age - wait_time >= duration {
            // Remove old entities
            self.entity.remove();
            return;
        }

        // When the waiting period ends, notify clients so they render full particles
        if age == wait_time && wait_time > 0 {
            self.entity.set_synced_data(
                rocketmc_data::tracked_data::area_effect_cloud::WAITING,
                false,
            );
        }

        if age < wait_time {
            // Respect waiting/grace period
            return;
        }

        // Update radius. A decaying cloud that shrinks below half a block is
        // gone, matching vanilla's `radius < 0.5F` discard.
        let mut current_radius;
        {
            let mut radius = self
                .radius
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let delta = *self
                .radius_on_tick
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if delta == 0.0 {
                current_radius = *radius;
            } else {
                *radius += delta;
                current_radius = *radius;
                if current_radius < 0.5 {
                    self.entity.remove();
                    return;
                }

                // Send new radius
                self.entity.set_synced_data(
                    rocketmc_data::tracked_data::area_effect_cloud::RADIUS,
                    current_radius,
                );
            }
        }

        // Vanilla only touches the victim list every 5 ticks.
        if age % 5 != 0 {
            return;
        }

        // Clean expired victim entries (stored as the age at which the entity
        // becomes eligible again).
        {
            let mut map = self
                .reapplication_map
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            map.retain(|_, expiry| age < *expiry);
            if self
                .effects
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
            {
                map.clear();
                return;
            }
        }

        // Apply effects to nearby entities if eligible. Vanilla measures the
        // horizontal distance only, and always applies (addEffect merges with
        // an existing instance); re-application is throttled purely by the
        // victim map.
        let pos = self.entity.pos.load();
        let radius_f = current_radius as f64;
        let min = Vector3::new(pos.x - radius_f, pos.y - radius_f, pos.z - radius_f);
        let max = Vector3::new(pos.x + radius_f, pos.y + radius_f, pos.z + radius_f);
        let aabb = BoundingBox::new(min, max);
        let world = self.entity.world.load();

        // The Ender Dragon remains active on Peaceful, but its breath clouds
        // must not harm players. Scope this exception to dragon-breath clouds
        // so player-created harmful potion clouds are unaffected.
        let is_dragon_breath_cloud = self
            .item_stack
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .item
            == &rocketmc_data::item::Item::DRAGON_BREATH;
        if is_dragon_breath_cloud
            && world.level_info.load().difficulty == rocketmc_util::Difficulty::Peaceful
        {
            return;
        }

        let mut candidates = world.get_entities_at_box(&aabb);
        let players = world.get_players_at_box(&aabb);
        for p in players {
            candidates.push(p.clone() as Arc<dyn EntityBase>);
        }

        let eligible = |cand: &Arc<dyn EntityBase>, current_radius: f32| -> bool {
            // Skip self and other `AreaEffectCloud` entities
            if cand.get_entity().entity_id == self.get_entity().entity_id
                || *cand.get_entity().entity_type
                    == rocketmc_data::entity::EntityType::AREA_EFFECT_CLOUD
            {
                return false;
            }

            // Only living entities can receive effects
            if cand.get_living_entity().is_none() {
                return false;
            }

            if self
                .reapplication_map
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .contains_key(&cand.get_entity().entity_id)
            {
                return false;
            }

            // Horizontal distance only.
            let pos_e = cand.get_entity().pos.load();
            let dx = pos_e.x - pos.x;
            let dz = pos_e.z - pos.z;
            dx * dx + dz * dz <= f64::from(current_radius * current_radius)
        };

        let affected_ids: Vec<i32> = candidates
            .iter()
            .filter(|cand| eligible(cand, current_radius))
            .map(|cand| cand.get_entity().entity_id)
            .collect();
        let mut allowed_ids = None;
        if !affected_ids.is_empty()
            && let Some(server) = self.entity.get_server()
        {
            let mut event =
                crate::plugin::api::events::entity::area_effect_cloud_apply::AreaEffectCloudApplyEvent::new(
                    self.entity.entity_id,
                    affected_ids,
                );
            server.plugin_manager.fire_blocking(&server, &mut event);
            // Cancelling skips this round; handlers may drop entities from the list.
            if event.cancelled {
                return;
            }
            allowed_ids = Some(event.affected_entities);
        }

        for cand in candidates {
            let cand_clone = cand.clone();
            if !eligible(&cand_clone, current_radius) {
                continue;
            }
            let ent_id = cand_clone.get_entity().entity_id;
            if allowed_ids
                .as_ref()
                .is_some_and(|ids| !ids.contains(&ent_id))
            {
                continue;
            }
            let Some(living) = cand_clone.get_living_entity() else {
                continue;
            };

            let effs_clone = self
                .effects
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();

            // Vanilla applies with fixed quarter durations / half instant
            // potency regardless of where in the cloud the entity stands.
            let owner_entity = (*self
                .owner_uuid
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner))
            .and_then(|uuid| self.entity.world.load().get_entity_by_uuid(uuid));
            crate::item::potion::PotionContents::apply_effects_to(
                living,
                effs_clone,
                1.0,
                crate::item::potion::PotionApplicationSource::AreaEffectCloud,
                Some(crate::entity::living::EffectSource {
                    direct: self,
                    owner: owner_entity.as_deref(),
                }),
            );

            // Set reapplication delay for this entity
            let delay = *self
                .reapplication_delay
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            self.reapplication_map
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(ent_id, age + delay);

            // Apply radius-on-use (shrink)
            let radius_on_use = *self
                .radius_on_use
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if radius_on_use != 0.0 {
                let mut radius_lock = self
                    .radius
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *radius_lock += radius_on_use;
                current_radius = *radius_lock;
                if current_radius < 0.5 {
                    drop(radius_lock);
                    self.entity.remove();
                    return;
                }
                drop(radius_lock);

                // Send updated radius to clients
                self.entity.set_synced_data(
                    rocketmc_data::tracked_data::area_effect_cloud::RADIUS,
                    current_radius,
                );
            }

            // Apply duration-on-use (shorten lifespan)
            let duration_on_use = *self
                .duration_on_use
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if duration_on_use != 0 {
                let mut duration_lock = self
                    .duration
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if *duration_lock != -1 {
                    *duration_lock += duration_on_use;
                    if *duration_lock <= 0 {
                        drop(duration_lock);
                        self.entity.remove();
                        return;
                    }
                }
            }
        }
    }

    fn get_entity(&self) -> &Entity {
        &self.entity
    }

    fn get_living_entity(&self) -> Option<&crate::entity::living::LivingEntity> {
        None
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }
}
