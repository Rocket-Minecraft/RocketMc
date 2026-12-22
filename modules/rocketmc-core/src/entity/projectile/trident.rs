use crate::entity::projectile::owner::ProjectileOwner;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::{
    entity::{Entity, EntityBase, living::LivingEntity, player::Player},
    server::Server,
};
use rocketmc_data::damage::DamageType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_protocol::java::client::play::CEntityVelocity;
use rocketmc_util::math::boundingbox::BoundingBox;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

use super::arrow::ArrowPickup;
use super::{ProjectileHit, calculate_ray_intersection, projectile_collide_cancelled};

pub struct TridentEntity {
    pub entity: Entity,
    pub owner: ProjectileOwner,
    pub item_stack: Arc<Mutex<ItemStack>>,
    pub pickup: ArrowPickup,
    pub in_ground: AtomicBool,
    pub in_ground_time: AtomicU32,
    pub life: AtomicU32,
    pub shake_time: AtomicU8,
    pub has_hit: AtomicBool,
    pub last_block_pos: Arc<std::sync::RwLock<Option<BlockPos>>>,
    /// Vanilla `dealtDamage`: set after hitting an entity (or sitting in the ground a few ticks);
    /// a Loyalty trident then flies back to its owner.
    pub dealt_damage: AtomicBool,
    /// Ticks spent returning (vanilla `clientSideReturnTridentTickCount`).
    pub return_ticks: AtomicI32,
}

impl TridentEntity {
    const BASE_DAMAGE: f64 = 8.0;
    const AIR_INERTIA: f64 = 0.99;
    const WATER_INERTIA: f64 = 0.9;
    const GRAVITY: f64 = 0.05;
    const DESPAWN_TIME: u32 = 1200;

    fn loyalty_level(&self) -> i32 {
        self.item_stack
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_enchantment_level(&rocketmc_data::Enchantment::LOYALTY)
    }

    pub fn has_channeling(&self) -> bool {
        self.item_stack
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_enchantment_level(&rocketmc_data::Enchantment::CHANNELING)
            > 0
    }

    /// Vanilla Loyalty flight: no physics, accelerating toward the owner's eyes.
    /// Returns `true` if the trident is returning this tick.
    fn tick_return(&self, world: &Arc<crate::world::World>) -> bool {
        let loyalty = self.loyalty_level();
        if loyalty <= 0 {
            return false;
        }
        // Vanilla: a trident that sat in the ground for more than 4 ticks also comes back.
        if self.in_ground.load(Ordering::Relaxed) && self.in_ground_time.load(Ordering::Relaxed) > 4
        {
            self.dealt_damage.store(true, Ordering::Relaxed);
        }
        if !self.dealt_damage.load(Ordering::Relaxed) {
            return false;
        }
        let Some(owner) = self.owner.get(world) else {
            return false;
        };
        let owner_entity = owner.get_entity();
        if !owner_entity.is_alive() {
            return false;
        }

        let entity = self.get_entity();
        self.in_ground.store(false, Ordering::Relaxed);

        let pos = entity.pos.load();
        let eye = Vector3::new(
            owner_entity.pos.load().x,
            owner_entity.pos.load().y + f64::from(owner_entity.entity_dimension.load().eye_height),
            owner_entity.pos.load().z,
        );
        let delta = eye.sub(&pos);
        let level = f64::from(loyalty);

        let new_y = delta.y.mul_add(0.015 * level, pos.y);
        let accel = delta
            .normalize()
            .multiply(0.05 * level, 0.05 * level, 0.05 * level);
        let velocity = entity
            .velocity
            .load()
            .multiply(0.95, 0.95, 0.95)
            .add(&accel);
        entity.velocity.store(velocity);
        entity.set_pos(Vector3::new(pos.x, new_y, pos.z).add(&velocity));

        let len = velocity.horizontal_length();
        entity.set_rotation(
            velocity.x.atan2(velocity.z) as f32 * 57.295_776,
            velocity.y.atan2(len) as f32 * 57.295_776,
        );

        if self.return_ticks.fetch_add(1, Ordering::Relaxed) == 0 {
            world.play_sound_fine(
                Sound::ItemTridentReturn,
                SoundCategory::Neutral,
                &entity.pos.load(),
                10.0,
                1.0,
            );
        }
        world.broadcast_to_chunk(
            entity.chunk_pos.load(),
            &CEntityVelocity::new(entity.entity_id.into(), velocity),
        );
        true
    }

    pub fn new(entity: Entity, owner: Option<&Entity>) -> Self {
        Self {
            entity,
            owner: ProjectileOwner::new(owner),
            item_stack: Arc::new(Mutex::new(ItemStack::new(1, &Item::TRIDENT))),
            pickup: ArrowPickup::Disallowed,
            in_ground: AtomicBool::new(false),
            in_ground_time: AtomicU32::new(0),
            life: AtomicU32::new(0),
            shake_time: AtomicU8::new(0),
            has_hit: AtomicBool::new(false),
            last_block_pos: Arc::new(std::sync::RwLock::new(None)),
            dealt_damage: AtomicBool::new(false),
            return_ticks: AtomicI32::new(0),
        }
    }

    pub fn new_shot(
        entity: Entity,
        shooter: &Entity,
        item_stack: ItemStack,
        pickup: ArrowPickup,
    ) -> Self {
        let mut owner_pos = shooter.pos.load();
        owner_pos.y = owner_pos.y + f64::from(shooter.entity_dimension.load().eye_height) - 0.1;
        entity.set_pos(owner_pos);
        entity.set_velocity(Vector3::new(0.0, 0.1, 0.0));

        Self {
            entity,
            owner: ProjectileOwner::new(Some(shooter)),
            item_stack: Arc::new(Mutex::new(item_stack)),
            pickup,
            in_ground: AtomicBool::new(false),
            in_ground_time: AtomicU32::new(0),
            life: AtomicU32::new(0),
            shake_time: AtomicU8::new(0),
            has_hit: AtomicBool::new(false),
            last_block_pos: Arc::new(std::sync::RwLock::new(None)),
            dealt_damage: AtomicBool::new(false),
            return_ticks: AtomicI32::new(0),
        }
    }

    /// Applies projectile-spawned enchantment effects matching vanilla `Projectile::applyOnProjectileSpawned`.
    pub fn apply_on_projectile_spawned(&self, pickup_item_stack: &ItemStack) {
        super::apply_on_projectile_spawned(self.get_entity(), pickup_item_stack, None, None);
    }

    pub fn set_velocity_from_rotation(
        &self,
        pitch: f32,
        yaw: f32,
        roll: f32,
        speed: f32,
        divergence: f32,
    ) {
        let yaw_rad = yaw.to_radians();
        let pitch_rad = pitch.to_radians();
        let roll_rad = (pitch + roll).to_radians();

        let x = -yaw_rad.sin() * pitch_rad.cos();
        let y = -roll_rad.sin();
        let z = yaw_rad.cos() * pitch_rad.cos();

        self.set_velocity(
            f64::from(x),
            f64::from(y),
            f64::from(z),
            f64::from(speed),
            f64::from(divergence),
        );
    }

    pub fn set_velocity(&self, x: f64, y: f64, z: f64, power: f64, uncertainty: f64) {
        fn next_triangular(mode: f64, deviation: f64) -> f64 {
            deviation.mul_add(rand::random::<f64>() - rand::random::<f64>(), mode)
        }

        let velocity = Vector3::new(x, y, z)
            .normalize()
            .add_raw(
                next_triangular(0.0, 0.017_227_5 * uncertainty),
                next_triangular(0.0, 0.017_227_5 * uncertainty),
                next_triangular(0.0, 0.017_227_5 * uncertainty),
            )
            .multiply(power, power, power);

        self.entity.velocity.store(velocity);
        let len = velocity.horizontal_length();
        self.entity.set_rotation(
            velocity.x.atan2(velocity.z) as f32 * 57.295_776,
            velocity.y.atan2(len) as f32 * 57.295_776,
        );
    }

    fn should_skip_collision(&self, self_ent: &Entity, other: &Arc<dyn EntityBase>) -> bool {
        let other_ent = other.get_entity();

        // Don't collide with self
        if other_ent.entity_id == self_ent.entity_id {
            return true;
        }

        // Vanilla `Player.isPickable`: a spectator is never a projectile
        // target (`EntitySelector.NO_SPECTATORS` on the entity query).
        if other.is_spectator() {
            return true;
        }

        if !self.owner.can_hit(&self_ent.world.load(), other_ent) {
            return true;
        }

        // Skip other projectiles and item entities
        if other_ent.entity_type == &rocketmc_data::entity::EntityType::ARROW
            || other_ent.entity_type == &rocketmc_data::entity::EntityType::TRIDENT
            || other_ent.entity_type == &rocketmc_data::entity::EntityType::ITEM
            || other_ent.entity_type == &rocketmc_data::entity::EntityType::FALLING_BLOCK
        {
            return true;
        }

        false
    }
}

impl EntityBase for TridentEntity {
    fn get_projectile_owner(&self) -> Option<&ProjectileOwner> {
        Some(&self.owner)
    }

    fn tick(&self, caller: &dyn EntityBase, _server: &Server) {
        let entity = self.get_entity();
        let world = entity.world.load();
        self.owner.check_left_owner(entity);

        if self.tick_return(&entity.world.load_full()) {
            return;
        }

        // Handle shake time
        let shake = self.shake_time.load(Ordering::Relaxed);
        if shake > 0 {
            self.shake_time.store(shake - 1, Ordering::Relaxed);
        }

        if self.in_ground.load(Ordering::Relaxed) {
            let _in_ground_time = self.in_ground_time.fetch_add(1, Ordering::Relaxed);
            let life = self.life.fetch_add(1, Ordering::Relaxed);

            // Despawn after enough time
            if life >= Self::DESPAWN_TIME {
                entity.remove();
            }
            return;
        }

        // Trident is flying
        let start_pos = entity.pos.load();
        let mut velocity = entity.velocity.load();

        // Apply gravity
        velocity.y -= Self::GRAVITY;

        // Apply inertia (air resistance or water drag)
        let inertia = if entity.touching_water.load(Ordering::Relaxed) {
            Self::WATER_INERTIA
        } else {
            Self::AIR_INERTIA
        };
        velocity = velocity.multiply(inertia, inertia, inertia);

        entity.velocity.store(velocity);

        // Update rotation based on velocity
        let len = velocity.horizontal_length();
        entity.set_rotation(
            velocity.x.atan2(velocity.z) as f32 * 57.295_776,
            velocity.y.atan2(len) as f32 * 57.295_776,
        );

        // Move trident
        let new_pos = start_pos.add(&velocity);
        entity.set_pos(new_pos);

        // Broadcast velocity update
        let packet = CEntityVelocity::new(entity.entity_id.into(), velocity);
        let chunk_pos = entity.chunk_pos.load();
        world.broadcast_to_chunk(chunk_pos, &packet);

        // Check for collisions using raycasting
        let search_box = BoundingBox::new(
            Vector3::new(
                start_pos.x.min(new_pos.x),
                start_pos.y.min(new_pos.y),
                start_pos.z.min(new_pos.z),
            ),
            Vector3::new(
                start_pos.x.max(new_pos.x),
                start_pos.y.max(new_pos.y),
                start_pos.z.max(new_pos.z),
            ),
        )
        .expand(0.3, 0.3, 0.3);

        let mut closest_t = 1.0f64;
        let mut hit = None;

        // Block collisions
        let (block_cols, block_positions) =
            world.get_block_collisions(search_box, self.get_entity());
        for (idx, bb) in block_cols.iter().enumerate() {
            if let Some(t) = calculate_ray_intersection(&start_pos, &velocity, bb)
                && t < closest_t
            {
                closest_t = t;

                // Map back to block pos
                for (len, pos) in &block_positions {
                    if idx < *len {
                        let hit_pos = start_pos.add(&velocity.multiply(t, t, t));
                        hit = Some(ProjectileHit::Block {
                            pos: *pos,
                            face: get_hit_face(hit_pos, *pos),
                            hit_pos,
                            normal: velocity.normalize().multiply(-1.0, -1.0, -1.0),
                        });
                        break;
                    }
                }
            }
        }

        // Entity collisions. Players live outside the non-player entity index,
        // so both queries are merged here — vanilla `Level.getEntities` has no
        // such split, and a trident that only tests non-players can never hit
        // the player a drowned is aiming at (same merge as
        // `ThrownItemEntity::process_tick`).
        let mut candidates = world.get_entities_at_box(&search_box);
        candidates.extend(
            world
                .get_players_at_box(&search_box)
                .into_iter()
                .map(|player| player as Arc<dyn EntityBase>),
        );
        for cand in candidates {
            if self.should_skip_collision(entity, &cand) {
                continue;
            }

            let ebb = cand.get_entity().bounding_box.load().expand(0.3, 0.3, 0.3);
            if let Some(t) = calculate_ray_intersection(&start_pos, &velocity, &ebb)
                && t < closest_t
            {
                let hit_pos = start_pos.add(&velocity.multiply(t, t, t));
                if projectile_collide_cancelled(&world, entity, cand.as_ref(), hit_pos) {
                    continue;
                }
                closest_t = t;
                hit = Some(ProjectileHit::Entity {
                    entity: cand.clone(),
                    hit_pos,
                    normal: velocity.normalize().multiply(-1.0, -1.0, -1.0),
                });
            }
        }

        // Handle hit
        if let Some(h) = hit
            && !self.has_hit.swap(true, Ordering::SeqCst)
        {
            // Entity hits resolve before the trident moves this tick (vanilla), so the
            // knockback is aimed from where it came from, not from past the victim.
            let entity_hit = matches!(h, ProjectileHit::Entity { .. });
            if entity_hit {
                entity.set_pos(start_pos);
            }
            caller.on_hit(h);
            if entity_hit && !entity.is_removed() {
                entity.set_pos(new_pos);
            }
        }
    }

    fn get_entity(&self) -> &Entity {
        &self.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        None
    }
    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }

    fn on_hit(&self, hit: ProjectileHit) {
        let entity = self.get_entity();
        let world = entity.world.load();

        match hit {
            ProjectileHit::Block {
                pos, face, hit_pos, ..
            } => {
                self.in_ground.store(true, Ordering::Relaxed);
                self.shake_time.store(7, Ordering::Relaxed);
                *self
                    .last_block_pos
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(pos);

                let block = world.get_block(&pos);
                let state = world.get_block_state(&pos);
                if let Some(server) = world.server.upgrade() {
                    world.block_registry.on_projectile_hit(
                        block, &world, self, &pos, state, &hit_pos, face, &server,
                    );
                }

                // Stop the trident
                entity.velocity.store(Vector3::new(0.0, 0.0, 0.0));
                entity.set_pos(hit_pos);

                // Vanilla `AbstractArrow.onHitBlock` plays the ground-hit sound
                // with a slightly randomized pitch (1.2 / (rand * 0.2 + 0.9)).
                world.play_sound_fine(
                    Sound::ItemTridentHitGround,
                    SoundCategory::Neutral,
                    &hit_pos,
                    1.0,
                    1.2 / (rand::random::<f32>() * 0.2 + 0.9),
                );
            }
            ProjectileHit::Entity {
                entity: target,
                hit_pos,
                ..
            } => {
                let mut damage = Self::BASE_DAMAGE;

                // Apply Impaling enchantment extra damage
                if let Some(enchantments) = self
                    .item_stack
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get_data_component::<rocketmc_data::data_component_impl::EnchantmentsImpl>()
                {
                    for (enchantment, level) in enchantments.enchantment.iter() {
                        if **enchantment == rocketmc_data::Enchantment::IMPALING {
                            let in_water =
                                target.get_entity().touching_water.load(Ordering::Relaxed);
                            if in_water {
                                damage += 1.25 * f64::from(*level);
                            }
                        }
                    }
                }

                let damage_val = damage as f32;
                let trident_owner = self.owner.get(&world);
                target.damage_with_context(
                    &*target,
                    damage_val,
                    DamageType::TRIDENT,
                    None,
                    Some(self),
                    Some(trident_owner.as_deref().unwrap_or(self)),
                );
                self.dealt_damage.store(true, Ordering::Relaxed);

                // Vanilla Channeling (`ThrownTrident.onHitEntity`): during a
                // thunderstorm, with open sky above a LIVING target, the trident
                // summons lightning at the target's position and the deferred
                // hit sound becomes `item.trident.thunder` at volume 5.0
                // (replacing `item.trident.hit`, which would otherwise play).
                // Dry biomes work — only the storm and sky access matter.
                let mut hit_sound = Sound::ItemTridentHit;
                let mut hit_volume = 1.0;
                let target_pos = target.get_entity().block_pos.load();
                if self.has_channeling()
                    && world.is_thundering()
                    && world.can_see_sky(&target_pos)
                    && target.get_living_entity().is_some()
                {
                    // The thrower is credited with the strike so the
                    // Channeled Lightning / Lightning Strike advancements
                    // can trigger (vanilla `LightningBolt.setCause`).
                    let cause = self.owner.get_player(&world);
                    entity.world.load_full().strike_lightning_with_cause(
                        Vector3::new(
                            f64::from(target_pos.0.x) + 0.5,
                            f64::from(target_pos.0.y),
                            f64::from(target_pos.0.z) + 0.5,
                        ),
                        false,
                        cause.as_ref(),
                    );
                    hit_sound = Sound::ItemTridentThunder;
                    hit_volume = 5.0;
                }

                // Play the (possibly replaced) hit sound with vanilla's
                // volume-extended range handling.
                world.play_sound_fine(hit_sound, SoundCategory::Neutral, &hit_pos, hit_volume, 1.0);

                // Standard bounce/fall-back behavior
                entity.velocity.store(Vector3::new(0.0, -0.1, 0.0));
                self.has_hit.store(false, Ordering::Relaxed); // Let it hit the ground
            }
        }
    }

    fn receives_player_touch(&self) -> bool {
        true
    }

    fn on_player_collision(&self, player: &Arc<Player>) {
        // Can only pick up when on the ground, or while flying back to its owner
        if !self.in_ground.load(Ordering::Relaxed) && self.return_ticks.load(Ordering::Relaxed) == 0
        {
            return;
        }

        match self.pickup {
            ArrowPickup::Disallowed => return,
            ArrowPickup::CreativeOnly if !player.is_creative() => return,
            _ => {}
        }

        let mut stack = self
            .item_stack
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if player.is_creative() || player.inventory.insert_stack_anywhere(&mut stack) {
            player.increment_stat(
                rocketmc_data::statistic::StatisticCategory::PickedUp,
                stack.item.id as i32,
                1,
            );
            player.living_entity.pickup(&self.entity, 1);
            self.get_entity().remove();
        }
    }
}

/// Get the face of the block that was hit
fn get_hit_face(hit_pos: Vector3<f64>, block_pos: BlockPos) -> rocketmc_data::BlockDirection {
    let local = hit_pos.sub(&block_pos.0.to_f64());
    let eps = 1.0e-4;

    if local.x <= eps {
        rocketmc_data::BlockDirection::West
    } else if local.x >= 1.0 - eps {
        rocketmc_data::BlockDirection::East
    } else if local.y <= eps {
        rocketmc_data::BlockDirection::Down
    } else if local.y >= 1.0 - eps {
        rocketmc_data::BlockDirection::Up
    } else if local.z <= eps {
        rocketmc_data::BlockDirection::North
    } else {
        rocketmc_data::BlockDirection::South
    }
}
