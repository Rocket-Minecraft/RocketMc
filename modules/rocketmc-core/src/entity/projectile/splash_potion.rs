use crate::entity::projectile::owner::ProjectileOwner;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use crate::entity::projectile::ProjectileHit;
use crate::{
    entity::{Entity, EntityBase, projectile::ThrownItemEntity},
    server::Server,
};
use rocketmc_data::Block;
use rocketmc_data::block_properties::{
    BlockProperties, CampfireLikeProperties, CandleLikeProperties,
};
use rocketmc_data::game_event::GameEvent;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::tag::Taggable;
use rocketmc_protocol::java::client::play::CWorldEvent;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_util::math::{boundingbox::BoundingBox, vector2::Vector2};
use rocketmc_util::math::{position::BlockPos, vector2::to_chunk_pos};
use rocketmc_world::world::BlockFlags;

const GRAVITY: f64 = 0.05;
const SPLASH_RANGE_SQ: f64 = 16.0;
const SPLASH_RANGE: f64 = 4.0;

pub struct SplashPotionEntity {
    pub thrown: ThrownItemEntity,
    pub item_stack: RwLock<ItemStack>,
}

impl SplashPotionEntity {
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
            item_stack: RwLock::new(ItemStack::new(1, &rocketmc_data::item::Item::SPLASH_POTION)),
        }
    }

    pub fn new_shot(entity: Entity, shooter: &Entity) -> Self {
        let thrown = ThrownItemEntity::new(entity, shooter, GRAVITY);
        thrown.entity.set_velocity(Vector3::new(0.0, 0.1, 0.0));
        Self {
            thrown,
            item_stack: RwLock::new(ItemStack::new(1, &rocketmc_data::item::Item::SPLASH_POTION)),
        }
    }

    pub fn set_item_stack(&self, item_stack: ItemStack) {
        let mut write = self
            .item_stack
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *write = item_stack;
    }

    pub fn hurts_water_sensitive_entities(&self) -> bool {
        let stack = self
            .item_stack
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        potion_has_tag(
            &stack,
            &rocketmc_data::tag::Potion::MINECRAFT_HURTS_WATER_SENSITIVE_ENTITIES,
        )
    }
}

fn is_water_potion(stack: &ItemStack) -> bool {
    potion_has_tag(stack, &rocketmc_data::tag::Potion::MINECRAFT_DOUSES_FIRE)
}

/// Tag check against the potion named by the stack's `PotionContents`
/// (the generated `Potion` type has no `Taggable` impl).
fn potion_has_tag(stack: &ItemStack, tag: &rocketmc_data::tag::Tag) -> bool {
    let Some(potion_id) = stack
        .get_data_component::<rocketmc_data::data_component_impl::PotionContentsImpl>()
        .and_then(|pc| pc.potion_id)
    else {
        return false;
    };
    let Some(potion) = u8::try_from(potion_id)
        .ok()
        .and_then(rocketmc_data::potion::Potion::from_id)
    else {
        return false;
    };
    let (names, ids) = tag;
    names.contains(&potion.name) || ids.contains(&u16::from(potion.id))
}

/// Squared box-to-box distance, vanilla `AABB.distanceToSqr(AABB)`.
fn aabb_distance_sq(a: &BoundingBox, b: &BoundingBox) -> f64 {
    let dx = (a.min.x - b.max.x).max(0.0).max(b.min.x - a.max.x);
    let dy = (a.min.y - b.max.y).max(0.0).max(b.min.y - a.max.y);
    let dz = (a.min.z - b.max.z).max(0.0).max(b.min.z - a.max.z);
    dx * dx + dy * dy + dz * dz
}

/// Vanilla `AbstractThrownPotion.douseFire`: `#fire` tag blocks are removed,
/// lit candles are blown out and lit campfires are doused.
fn douse_fire(world: &Arc<crate::world::World>, pos: &BlockPos) {
    let (block, state) = world.get_block_and_state(pos);
    if block.has_tag(&rocketmc_data::tag::Block::MINECRAFT_FIRE) {
        world.set_block_state(pos, Block::AIR.default_state.id, BlockFlags::NOTIFY_ALL);
    } else if CandleLikeProperties::handles_block_id(block.id) {
        let mut props = CandleLikeProperties::from_state_id(state.id);
        if props.lit {
            props.lit = false;
            world.set_block_state(pos, props.to_state_id(block), BlockFlags::NOTIFY_ALL);
        }
    } else if CampfireLikeProperties::handles_block_id(block.id) {
        let mut props = CampfireLikeProperties::from_state_id(state.id);
        if props.lit {
            world.sync_world_event(
                rocketmc_data::world::WorldEvent::SoundExtinguishFire,
                *pos,
                0,
            );
            world.emit_game_event(GameEvent::BlockChange.name(), pos.to_centered_f64());
            props.lit = false;
            world.set_block_state(pos, props.to_state_id(block), BlockFlags::NOTIFY_ALL);
        }
    }
}

/// Vanilla `AbstractThrownPotion.onHitBlock`'s dousing pass: the block in front
/// of the hit face, the hit block itself, and the four horizontal neighbours of
/// the block in front.
pub(crate) fn douse_fire_around_hit(
    world: &Arc<crate::world::World>,
    hit_pos: &BlockPos,
    face: rocketmc_data::BlockDirection,
    stack: &ItemStack,
) {
    if !is_water_potion(stack) {
        return;
    }
    let effect_pos = hit_pos.offset(face.to_offset());
    douse_fire(world, &effect_pos);
    douse_fire(world, hit_pos);
    for dir in [
        rocketmc_data::BlockDirection::North,
        rocketmc_data::BlockDirection::South,
        rocketmc_data::BlockDirection::West,
        rocketmc_data::BlockDirection::East,
    ] {
        douse_fire(world, &effect_pos.offset(dir.to_offset()));
    }
}

/// Vanilla `AbstractThrownPotion.affectEntitiesAround`: water-tagged potions
/// damage water-sensitive entities and extinguish burning ones within a
/// (4, 2, 4) box around the potion, 4 blocks from its centre.
pub(crate) fn affect_entities_around(
    world: &Arc<crate::world::World>,
    projectile: &dyn EntityBase,
    stack: &ItemStack,
) {
    let hurts_water_sensitive = potion_has_tag(
        stack,
        &rocketmc_data::tag::Potion::MINECRAFT_HURTS_WATER_SENSITIVE_ENTITIES,
    );
    let extinguishes_entities = potion_has_tag(
        stack,
        &rocketmc_data::tag::Potion::MINECRAFT_EXTINGUISHES_ENTITIES,
    );
    let rehydrates_axolotls = potion_has_tag(
        stack,
        &rocketmc_data::tag::Potion::MINECRAFT_REHYDRATES_AXOLOTLS,
    );
    if !hurts_water_sensitive && !extinguishes_entities && !rehydrates_axolotls {
        return;
    }

    let potion = projectile.get_entity();
    let potion_pos = potion.pos.load();
    let search_box = potion.bounding_box.load().expand(4.0, 2.0, 4.0);
    for entity in world.get_all_at_box(&search_box) {
        if entity.get_living_entity().is_none() {
            continue;
        }
        let entity_pos = entity.get_entity().pos.load();
        if entity_pos.squared_distance_to_vec(&potion_pos) >= SPLASH_RANGE_SQ {
            continue;
        }
        if hurts_water_sensitive && entity.is_sensitive_to_water() {
            entity.damage_with_context(
                entity.as_ref(),
                1.0,
                rocketmc_data::damage::DamageType::INDIRECT_MAGIC,
                None,
                Some(projectile),
                None,
            );
        }
        if extinguishes_entities && entity.get_entity().is_on_fire() {
            entity.get_entity().extinguish();
        }
        // Vanilla `AbstractThrownPotion` rehydrates axolotls splashed by a
        // water potion (`#minecraft:rehydrates_axolotls`).
        if rehydrates_axolotls
            && let Some(axolotl) = entity
                .cast_any()
                .downcast_ref::<crate::entity::passive::axolotl::AxolotlEntity>()
        {
            axolotl.rehydrate();
        }
    }
}

impl EntityBase for SplashPotionEntity {
    fn get_projectile_owner(&self) -> Option<&ProjectileOwner> {
        Some(&self.thrown.owner)
    }

    fn init_data_tracker(&self) {
        let entity = self.get_entity();
        let stack = self
            .item_stack
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);

        // Sync the item stack
        entity.set_synced_data(
            rocketmc_data::tracked_data::splash_potion::ITEM_STACK,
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

    #[allow(clippy::too_many_lines)]
    fn on_hit(&self, hit: crate::entity::projectile::ProjectileHit) {
        let world = self.get_entity().world.load();
        let hit_pos = hit.hit_pos();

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

        // Vanilla `affectEntitiesAround` runs for every potion: water-tagged
        // potions hurt water-sensitive entities and extinguish burning ones.
        affect_entities_around(&world, self, &stack);

        let effects = crate::item::potion::PotionContents::read_potion_effects(&stack);

        // Calculate color: custom_color if present, else blend of effects, else default water color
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

        // Splash particles plus the matching break sound (vanilla sends both
        // world events; instant potions use 2007/1054, everything else
        // 2002/1053).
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

        // If no effects, just splash (like water bottles)
        if effects.is_empty() {
            return;
        }

        // Vanilla `ThrownSplashPotion.onHitAsPotion`: the potion's own box,
        // moved to the impact point, anchors the search; entities are matched
        // by box-to-box distance, not centre distance.
        let potion_entity = self.get_entity();
        let potion_pos = potion_entity.pos.load();
        let delta = Vector3::new(
            hit_pos.x - potion_pos.x,
            hit_pos.y - potion_pos.y,
            hit_pos.z - potion_pos.z,
        );
        let potion_box = potion_entity.bounding_box.load();
        let potion_aabb = BoundingBox::new(
            Vector3::new(
                potion_box.min.x + delta.x,
                potion_box.min.y + delta.y,
                potion_box.min.z + delta.z,
            ),
            Vector3::new(
                potion_box.max.x + delta.x,
                potion_box.max.y + delta.y,
                potion_box.max.z + delta.z,
            ),
        );
        let effect_aabb = potion_aabb.expand(4.0, 2.0, 4.0);

        // Vanilla `ProjectileUtil.computeMargin`: entity boxes grow by up to
        // 0.3 depending on how long the potion has been flying.
        let margin = ((potion_entity.tick_count.load(Ordering::Relaxed) - 2) as f32 / 20.0)
            .clamp(0.0, 0.3) as f64;

        // Gather entity and player candidates
        let mut candidates = world.get_entities_at_box(&effect_aabb);
        let players = world.get_players_at_box(&effect_aabb);
        for p in players {
            candidates.push(p.clone() as Arc<dyn EntityBase>);
        }

        // Vanilla `ThrownSplashPotion.applySplash(.., target)`: the entity the
        // potion struck directly always gets full potency (scale 1.0), however
        // far its box is from the impact box.
        let direct_hit_id = match &hit {
            ProjectileHit::Entity { entity, .. } => Some(entity.get_entity().entity_id),
            ProjectileHit::Block { .. } => None,
        };

        let mut affected: Vec<(Arc<dyn EntityBase>, f32)> = Vec::new();
        for cand in candidates {
            if cand.get_living_entity().is_some() {
                let entity_box = cand
                    .get_entity()
                    .bounding_box
                    .load()
                    .expand(margin, margin, margin);
                let dist = aabb_distance_sq(&potion_aabb, &entity_box);
                if dist < SPLASH_RANGE_SQ {
                    let mut scale = (1.0 - dist.sqrt() / SPLASH_RANGE).max(0.0) as f32;
                    if direct_hit_id == Some(cand.get_entity().entity_id) {
                        scale = 1.0;
                    }
                    affected.push((cand, scale));
                }
            }
        }

        let affected_ids: Vec<i32> = affected
            .iter()
            .map(|(c, _)| c.get_entity().entity_id)
            .collect();
        if let Some(server) = world.server.upgrade() {
            let mut event =
                crate::plugin::api::events::entity::potion_splash::PotionSplashEvent::new(
                    self.get_entity().entity_id,
                    block_pos,
                    stack.item.registry_key.to_string(),
                    affected_ids,
                );
            server.plugin_manager.fire_blocking(&server, &mut event);
            if event.cancelled {
                return;
            }
            affected.retain(|(c, _)| event.affected_entities.contains(&c.get_entity().entity_id));
        }

        let owner = self.thrown.owner.get(&world);
        for (cand, scale) in affected {
            if let Some(living) = cand.get_living_entity() {
                crate::item::potion::PotionContents::apply_effects_to(
                    living,
                    effects.clone(),
                    scale,
                    crate::item::potion::PotionApplicationSource::Splash,
                    Some(crate::entity::living::EffectSource {
                        direct: self,
                        owner: owner.as_deref(),
                    }),
                );
            }
        }
    }
}
