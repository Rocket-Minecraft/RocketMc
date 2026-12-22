use crate::entity::projectile::owner::ProjectileOwner;
use std::sync::RwLock;
use std::sync::atomic::AtomicBool;

use crate::entity::projectile::ProjectileHit;
use crate::entity::projectile::splash_potion::{affect_entities_around, douse_fire_around_hit};
use crate::{
    entity::{Entity, EntityBase, projectile::ThrownItemEntity},
    server::Server,
};
use rocketmc_data::item_stack::ItemStack;
use rocketmc_protocol::java::client::play::CWorldEvent;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector2::{Vector2, to_chunk_pos};
use rocketmc_util::math::vector3::Vector3;
use uuid::Uuid;

const GRAVITY: f64 = 0.05;

pub struct LingeringPotionEntity {
    pub thrown: ThrownItemEntity,
    pub item_stack: RwLock<ItemStack>,
}

impl LingeringPotionEntity {
    pub fn new(entity: Entity) -> Self {
        entity.set_velocity(Vector3::new(0.0, 0.1, 0.0));
        let thrown = ThrownItemEntity {
            entity,
            owner: ProjectileOwner::none(),
            collides_with_projectiles: false,
            has_hit: AtomicBool::new(false),
            gravity: GRAVITY,
        };

        Self {
            thrown,
            item_stack: RwLock::new(ItemStack::new(
                1,
                &rocketmc_data::item::Item::LINGERING_POTION,
            )),
        }
    }

    pub fn new_shot(entity: Entity, shooter: &Entity) -> Self {
        let thrown = ThrownItemEntity::new(entity, shooter, GRAVITY);
        thrown.entity.set_velocity(Vector3::new(0.0, 0.1, 0.0));
        Self {
            thrown,
            item_stack: RwLock::new(ItemStack::new(
                1,
                &rocketmc_data::item::Item::LINGERING_POTION,
            )),
        }
    }

    pub fn set_item_stack(&self, item_stack: ItemStack) {
        let mut write = self
            .item_stack
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *write = item_stack;
    }
}

impl EntityBase for LingeringPotionEntity {
    fn get_projectile_owner(&self) -> Option<&ProjectileOwner> {
        Some(&self.thrown.owner)
    }

    fn init_data_tracker(&self) {
        let entity = self.get_entity();
        let stack = self
            .item_stack
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        // Sync the item stack so the client renders the correct potion type
        entity.set_synced_data(
            rocketmc_data::tracked_data::lingering_potion::ITEM_STACK,
            rocketmc_protocol::codec::item_stack_seralizer::ItemStackSerializer::from(
                stack.clone(),
            ),
        );
    }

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

    fn on_hit(&self, hit: crate::entity::projectile::ProjectileHit) {
        let world = self.get_entity().world.load();
        let hit_pos = hit.hit_pos();

        // Read stored item stack and compute potion effects
        let stack = self
            .item_stack
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();

        // Vanilla `AbstractThrownPotion.onHitBlock`: `#douses_fire` potions put
        // out fire, candles and campfires around the struck block only.
        if let ProjectileHit::Block { pos, face, .. } = &hit {
            douse_fire_around_hit(&world, pos, *face, &stack);
        }

        // Vanilla `affectEntitiesAround` runs for every potion, including
        // lingering water bottles.
        affect_entities_around(&world, self, &stack);

        let effects = crate::item::potion::PotionContents::read_potion_effects(&stack);

        // Impact particles plus the matching break sound (1053/1054), sent as
        // world events exactly like vanilla.
        let mut color = 0x385dc6; // default water-like color
        if let Some(pc) =
            stack.get_data_component::<rocketmc_data::data_component_impl::PotionContentsImpl>()
        {
            if let Some(c) = pc.custom_color {
                color = c;
            } else if !effects.is_empty() {
                let mut r_sum = 0.0;
                let mut g_sum = 0.0;
                let mut b_sum = 0.0;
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
                color = (r << 16) | (g << 8) | b;
            }
        } else if !effects.is_empty() {
            let mut r_sum = 0.0;
            let mut g_sum = 0.0;
            let mut b_sum = 0.0;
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
            color = (r << 16) | (g << 8) | b;
        }

        let has_instant = effects.iter().any(|(e, _, _, _, _, _)| {
            e.id == rocketmc_data::effect::StatusEffect::INSTANT_DAMAGE.id
                || e.id == rocketmc_data::effect::StatusEffect::INSTANT_HEALTH.id
        });
        let (event_id, sound_event_id) = if has_instant {
            (
                2007,
                rocketmc_data::world::WorldEvent::SoundInstantPotionSplash as u16,
            )
        } else {
            (
                2002,
                rocketmc_data::world::WorldEvent::SoundSpellPotionSplash as u16,
            )
        };
        let block_pos = BlockPos(Vector3::new(
            hit_pos.x.floor() as i32,
            hit_pos.y.floor() as i32,
            hit_pos.z.floor() as i32,
        ));
        let chunk_pos = to_chunk_pos(&Vector2::new(block_pos.0.x, block_pos.0.z));
        world.broadcast_to_chunk(
            chunk_pos,
            &CWorldEvent::new(event_id, block_pos, color, false),
        );
        world.broadcast_to_chunk(
            chunk_pos,
            &CWorldEvent::new(i32::from(sound_event_id), block_pos, 0, false),
        );

        // Lingering potions without effects (water) leave no cloud.
        if effects.is_empty() {
            return;
        }

        if let Some(server) = world.server.upgrade() {
            let mut event = crate::plugin::api::events::entity::lingering_potion_splash::LingeringPotionSplashEvent::new(
                self.get_entity().entity_id,
                block_pos,
                stack.item.registry_key.to_string(),
            );
            server.plugin_manager.fire_blocking(&server, &mut event);
            if event.cancelled {
                return;
            }
        }

        // Vanilla `ThrownLingeringPotion.onHitAsPotion`: a cloud that hits an
        // entity spawns on the entity, otherwise on the potion itself.
        let cloud_position = match &hit {
            ProjectileHit::Entity { entity, .. } => entity.get_entity().pos.load(),
            ProjectileHit::Block { .. } => self.get_entity().pos.load(),
        };

        let cloud_entity = crate::entity::Entity::from_uuid(
            Uuid::new_v4(),
            world.clone(),
            cloud_position,
            &rocketmc_data::entity::EntityType::AREA_EFFECT_CLOUD,
        );
        // Vanilla `ThrownLingeringPotion`: radius 3, radiusOnUse -0.5,
        // duration 600, waitTime 10, radiusPerTick -radius/duration (-0.005);
        // durationOnUse stays at the default 0.
        let cloud = crate::entity::area_effect_cloud::AreaEffectCloudEntity::create(
            cloud_entity,
            stack,
            effects,
            600,
            3.0,
            20,
            10,
            -0.5,
            0,
        );

        world.spawn_entity(cloud);
    }
}
