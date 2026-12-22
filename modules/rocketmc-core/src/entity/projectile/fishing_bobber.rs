use crate::entity::projectile::owner::ProjectileOwner;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use crate::entity::experience_orb::ExperienceOrbEntity;
use crate::entity::item::ItemEntity;
use crate::entity::projectile::{ProjectileHit, is_projectile};
use crate::world::loot::{LootContextParameters, LootTableHandle, generate_loot_from_handle};
use crate::{
    entity::{Entity, EntityBase, living::LivingEntity, player::Player},
    server::Server,
};
use rand::{Rng, RngExt, rng};
use rocketmc_data::Block;
use rocketmc_data::attributes::Attributes;
use rocketmc_data::entity::{EntityStatus, EntityType};
use rocketmc_data::fluid::Fluid;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::Taggable;
use rocketmc_protocol::bedrock::server::ActorEventID;
use rocketmc_util::Hand;
use rocketmc_util::math::boundingbox::BoundingBox;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

pub struct FishingBobberEntity {
    pub entity: Entity,
    pub owner: ProjectileOwner,
    pub hooked_entity_id: AtomicI32,
    pub in_ground: AtomicBool,
    /// Vanilla `FishHookState.BOBBING`: set once the flying hook first touches water.
    pub bobbing: AtomicBool,
    /// Vanilla `openWater`: whether the hook has fished in open water for the whole current
    /// wait. Read by the `fishing_hook.in_open_water` loot predicate (treasure drops).
    pub open_water: AtomicBool,
    /// Vanilla `outOfWaterTime` (0..=10): ticks recently spent bobbing out of the water.
    pub out_of_water_time: AtomicI32,
    pub has_hit: AtomicBool,
    /// Vanilla `timeUntilLured`: first wait before a fish becomes interested.
    pub time_until_lured: AtomicI32,
    /// Vanilla `timeUntilHooked`: wait between a fish showing interest and the bite.
    pub time_until_hooked: AtomicI32,
    /// Vanilla `nibble`: length of the bite window the player can reel in during.
    pub nibble: AtomicI32,
    /// Vanilla `lureSpeed` (Lure level × 100 ticks), subtracted from every wait.
    pub lure_speed: AtomicI32,
    /// Vanilla `life`: ticks spent on the ground; the hook despawns at 1200.
    pub life: AtomicI32,
}

impl FishingBobberEntity {
    const AIR_INERTIA: f64 = 0.92;
    const GRAVITY: f64 = 0.03;

    pub fn new(entity: Entity, owner: &Player) -> Self {
        Self::new_with_rod(entity, owner, 0)
    }

    pub fn new_with_rod(entity: Entity, owner: &Player, time_reduction: i32) -> Self {
        let mut owner_pos = owner.living_entity.entity.pos.load();
        owner_pos.y += owner.living_entity.entity.get_eye_height() - 0.1;
        entity.set_pos(owner_pos);
        // Vanilla `FishingHook.getAddEntityPacket` sends the owner's entity id as the spawn
        // `data`; the client resolves its owner from it to draw the fishing line.
        entity
            .data
            .store(owner.living_entity.entity.entity_id, Ordering::Relaxed);

        Self {
            entity,
            owner: ProjectileOwner::new(Some(&owner.living_entity.entity)),
            hooked_entity_id: AtomicI32::new(0),
            in_ground: AtomicBool::new(false),
            bobbing: AtomicBool::new(false),
            open_water: AtomicBool::new(true),
            out_of_water_time: AtomicI32::new(0),
            has_hit: AtomicBool::new(false),
            // Vanilla arms `timeUntilLured` on the first bobbing tick through
            // `catchingFish`'s final `else`, not in the constructor.
            time_until_lured: AtomicI32::new(0),
            time_until_hooked: AtomicI32::new(0),
            nibble: AtomicI32::new(0),
            lure_speed: AtomicI32::new(time_reduction.max(0)),
            life: AtomicI32::new(0),
        }
    }

    pub fn reel_in(&self, player: &Player, rod: &ItemStack) -> i32 {
        let world = self.entity.world.load();
        let hooked_id = self.hooked_entity_id.load(Ordering::Relaxed);
        let mut dmg = 0;

        if hooked_id != 0
            && let Some(hooked) = world.get_entity_by_id(hooked_id)
        {
            // Vanilla `FishingHook.pullEntity`: the hooked entity's velocity is
            // REPLACED with (owner eye position − hooked entity position) × 0.1,
            // yanking it straight toward the angler's eyes.
            let owner_eye = player.living_entity.entity.get_eye_pos();
            let hooked_pos = hooked.get_entity().pos.load();
            let motion = owner_eye.sub(&hooked_pos).multiply(0.1, 0.1, 0.1);
            hooked.get_entity().set_velocity(motion);
            world.send_entity_status(
                &self.entity,
                EntityStatus::FishingRodReelIn,
                ActorEventID::FishhookHookTime,
            );
            dmg = if hooked.get_entity().entity_type == &EntityType::ITEM {
                3
            } else {
                5
            };
        } else if self.nibble.load(Ordering::Relaxed) > 0 {
            let luck =
                crate::enchantment::helper::EnchantmentHelper::modify_fishing_luck_bonus(rod, 0.0)
                    + player.living_entity.get_attribute_value(&Attributes::LUCK) as f32;
            let bobber_pos = self.entity.pos.load();
            let player_pos = player.get_entity().pos.load();
            let params = LootContextParameters {
                position: Some(bobber_pos),
                tool: Some(rod.clone()),
                this_entity: Some(self),
                world: Some(&world),
                luck,
                ..Default::default()
            };
            let handle = world
                .server
                .upgrade()
                .and_then(|s| {
                    s.datapack_manager
                        .get_loot_table("minecraft:gameplay/fishing")
                })
                .unwrap_or(LootTableHandle::Static(
                    &rocketmc_data::loot_table::GAMEPLAY_FISHING,
                ));
            let items = generate_loot_from_handle(&handle, 0, &params);
            let delta = player_pos - bobber_pos;
            let vy = delta.y * 0.1 + delta.length().sqrt() * 0.08;

            for item_stack in items {
                if item_stack.is_empty() {
                    continue;
                }
                if item_stack
                    .item
                    .has_tag(&rocketmc_data::tag::Item::MINECRAFT_FISHES)
                {
                    player.increment_stat(
                        rocketmc_data::statistic::StatisticCategory::Custom,
                        rocketmc_data::statistic::CustomStatistic::FishCaught as i32,
                        1,
                    );
                }
                player.trigger_advancement(
                    crate::entity::player::advancement::trigger::AdvancementTrigger::FishedItem {
                        item_id: format!("minecraft:{}", item_stack.item.registry_key),
                    },
                );
                let item_entity = ItemEntity::new_with_velocity(
                    Entity::new(world.clone(), bobber_pos, &EntityType::ITEM),
                    item_stack,
                    Vector3::new(delta.x * 0.1, vy, delta.z * 0.1),
                    0,
                );
                world.spawn_entity(Arc::new(item_entity));
            }

            let xp_amount = rand::rng().random_range(1..=6);
            ExperienceOrbEntity::spawn(&world, player_pos.add_raw(0.0, 0.5, 0.5), xp_amount);
            dmg = 1;
        }

        if self.in_ground.load(Ordering::Relaxed) {
            // Vanilla `FishingHook.retrieve` overrides the damage when the hook
            // is on the ground.
            dmg = 2;
        }

        dmg
    }

    /// Clears the hook's entity link (vanilla resets `DATA_HOOKED_ENTITY` to
    /// 0 so clients stop rendering the fishing line to a removed entity).
    fn unhook(&self, entity: &Entity) {
        self.hooked_entity_id.store(0, Ordering::Relaxed);
        entity.set_synced_data(
            rocketmc_data::tracked_data::fishing_bobber::HOOKED_ENTITY,
            0,
        );
    }

    /// Vanilla `FishingHook.catchingFish`: the three-phase bite state machine
    /// (`timeUntilLured` → `timeUntilHooked` → `nibble`), run every tick while
    /// the hook bobs in water.
    fn catching_fish(&self, world: &Arc<crate::world::World>, entity: &Entity) {
        // Rain above the bobber gives a 25% chance of counting down 2 instead
        // of 1; a blocked sky gives a 50% chance of not counting down. The two
        // rolls are additive, so rain and cover together leave the average
        // wait at 4/3 of the base, matching vanilla's `fishingSpeed`.
        let mut fishing_speed = 1i32;
        let pos = entity.pos.load();
        let above = BlockPos(Vector3::new(
            pos.x.floor() as i32,
            pos.y.floor() as i32,
            pos.z.floor() as i32,
        ))
        .up();
        let mut rng = rng();
        if rng.random::<f32>() < 0.25 && world.is_raining_at(&above) {
            fishing_speed += 1;
        }
        if rng.random::<f32>() < 0.5 && !world.can_see_sky(&above) {
            fishing_speed -= 1;
        }

        let nibble = self.nibble.load(Ordering::Relaxed);
        if nibble > 0 {
            // The bite window ticks down at a flat rate, and its expiry resets
            // both wait timers so the cycle re-arms from scratch.
            self.nibble.store(nibble - 1, Ordering::Relaxed);
            if nibble - 1 <= 0 {
                self.time_until_lured.store(0, Ordering::Relaxed);
                self.time_until_hooked.store(0, Ordering::Relaxed);
                entity.set_synced_data(
                    rocketmc_data::tracked_data::fishing_bobber::DATA_BITING,
                    false,
                );
            }
            return;
        }

        let time_until_hooked = self.time_until_hooked.load(Ordering::Relaxed);
        if time_until_hooked > 0 {
            let new_hooked = time_until_hooked - fishing_speed;
            self.time_until_hooked.store(new_hooked, Ordering::Relaxed);
            if new_hooked > 0 {
                Self::spawn_fish_approach_particles(world, entity, new_hooked, &mut rng);
            } else {
                // The bite: splash sound, particle burst and the synced biting
                // flag that makes clients dip the bobber.
                let pos = entity.pos.load();
                world.play_sound_fine(
                    Sound::EntityFishingBobberSplash,
                    SoundCategory::Neutral,
                    &pos,
                    0.25,
                    1.0 + (rng.random::<f32>() - rng.random::<f32>()) * 0.4,
                );
                let burst_pos = Vector3::new(pos.x, pos.y + 0.5, pos.z);
                world.spawn_particle(
                    burst_pos,
                    Vector3::new(0.25, 0.0, 0.25),
                    0.2,
                    6,
                    Particle::Bubble,
                );
                world.spawn_particle(
                    burst_pos,
                    Vector3::new(0.25, 0.0, 0.25),
                    0.2,
                    6,
                    Particle::Fishing,
                );
                self.nibble
                    .store(rng.random_range(20..=40), Ordering::Relaxed);
                entity.set_synced_data(
                    rocketmc_data::tracked_data::fishing_bobber::DATA_BITING,
                    true,
                );
            }
            return;
        }

        let time_until_lured = self.time_until_lured.load(Ordering::Relaxed);
        if time_until_lured > 0 {
            let new_lured = time_until_lured - fishing_speed;
            self.time_until_lured.store(new_lured, Ordering::Relaxed);
            Self::spawn_tease_particles(world, entity, new_lured, &mut rng);
            if new_lured <= 0 {
                self.time_until_hooked
                    .store(rng.random_range(20..=80), Ordering::Relaxed);
            }
            return;
        }

        // Arm the wait. Lure shortens it, and a roll that comes out negative
        // is simply re-rolled on the next tick, exactly like vanilla.
        let lure = self.lure_speed.load(Ordering::Relaxed);
        self.time_until_lured
            .store(rng.random_range(100..=600) - lure, Ordering::Relaxed);
    }

    /// The fish circling under the bobber during `timeUntilHooked`. The angle
    /// is drawn fresh each tick instead of walking vanilla's `fishAngle`.
    fn spawn_fish_approach_particles(
        world: &Arc<crate::world::World>,
        entity: &Entity,
        time_until_hooked: i32,
        rng: &mut impl Rng,
    ) {
        let pos = entity.pos.load();
        let angle = rng.random::<f64>() * std::f64::consts::TAU;
        let radius = time_until_hooked as f64 * 0.1;
        let fish_x = pos.x + angle.sin() * radius;
        let fish_z = pos.z + angle.cos() * radius;
        let fish_y = pos.y.floor() + 1.0;
        let below = BlockPos(Vector3::new(
            fish_x.floor() as i32,
            (fish_y - 1.0).floor() as i32,
            fish_z.floor() as i32,
        ));
        if world.get_block(&below) == &Block::WATER {
            if rng.random::<f32>() < 0.15 {
                world.spawn_particle(
                    Vector3::new(fish_x, fish_y - 0.1, fish_z),
                    Vector3::new(0.1, 0.1, 0.1),
                    0.0,
                    1,
                    Particle::Bubble,
                );
            }
            let fish_pos = Vector3::new(fish_x, fish_y, fish_z);
            world.spawn_particle(
                fish_pos,
                Vector3::new(0.04, 0.01, 0.04),
                0.0,
                1,
                Particle::Fishing,
            );
            world.spawn_particle(
                fish_pos,
                Vector3::new(0.04, 0.01, 0.04),
                0.0,
                1,
                Particle::Fishing,
            );
        }
    }

    /// Fish splashing at the surface while the player waits out `timeUntilLured`.
    fn spawn_tease_particles(
        world: &Arc<crate::world::World>,
        entity: &Entity,
        time_until_lured: i32,
        rng: &mut impl Rng,
    ) {
        let mut tease_chance = 0.15f32;
        if time_until_lured < 20 {
            tease_chance += (20 - time_until_lured) as f32 * 0.05;
        } else if time_until_lured < 40 {
            tease_chance += (40 - time_until_lured) as f32 * 0.02;
        } else if time_until_lured < 60 {
            tease_chance += (60 - time_until_lured) as f32 * 0.01;
        }

        if rng.random::<f32>() < tease_chance {
            let pos = entity.pos.load();
            let angle = rng.random::<f64>() * std::f64::consts::TAU;
            let dist = rng.random_range(25.0..=60.0);
            let fish_x = pos.x + angle.sin() * dist * 0.1;
            let fish_z = pos.z + angle.cos() * dist * 0.1;
            let fish_y = pos.y.floor() + 1.0;
            let below = BlockPos(Vector3::new(
                fish_x.floor() as i32,
                (fish_y - 1.0).floor() as i32,
                fish_z.floor() as i32,
            ));
            if world.get_block(&below) == &Block::WATER {
                world.spawn_particle(
                    Vector3::new(fish_x, fish_y, fish_z),
                    Vector3::new(0.1, 0.0, 0.1),
                    0.0,
                    rng.random_range(2..=3),
                    Particle::Splash,
                );
            }
        }
    }

    #[expect(clippy::too_many_lines)]
    pub fn process_tick(&self, caller: &dyn EntityBase) {
        let entity = self.get_entity();
        let world = entity.world.load();
        self.owner.check_left_owner(entity);

        // Vanilla `FishingHook.tick` starts with `super.tick()`, which refreshes the
        // fluid state. Nothing else ticks the bobber's base entity, so `touching_water`
        // used to stay false forever: the hook never counted a bite down, fell through
        // the water and landed on the lake bed.
        entity.update_fluid_state(caller);

        // Vanilla `shouldStopFishing`: the hook despawns when the owner is
        // gone, is not holding a fishing rod in either hand, or is more than
        // 32 blocks away.
        if let Some(owner_base) = self.owner.get(&world) {
            let owner_pos = owner_base.get_entity().pos.load();
            let hook_pos = entity.pos.load();
            let holding_rod = owner_base.get_player().is_some_and(|player| {
                player
                    .inventory()
                    .get_stack_in_hand(Hand::Right)
                    .get_item()
                    .id
                    == Item::FISHING_ROD.id
                    || player
                        .inventory()
                        .get_stack_in_hand(Hand::Left)
                        .get_item()
                        .id
                        == Item::FISHING_ROD.id
            });
            if !holding_rod
                || owner_pos.squared_distance_to_vec(&hook_pos) > 1024.0
                || owner_base.get_entity().removed.load(Ordering::Relaxed)
            {
                entity.remove();
                return;
            }
        } else {
            entity.remove();
            return;
        }

        // Vanilla `life`: a hook resting on the ground despawns after 1200 ticks.
        if self.in_ground.load(Ordering::Relaxed) {
            let life = self.life.fetch_add(1, Ordering::Relaxed) + 1;
            if life >= 1200 {
                entity.remove();
            }
            return;
        }
        self.life.store(0, Ordering::Relaxed);

        let hooked_id = self.hooked_entity_id.load(Ordering::Relaxed);
        if hooked_id != 0 {
            if let Some(hooked) = world.get_entity_by_id(hooked_id) {
                if hooked.get_entity().removed.load(Ordering::Relaxed) {
                    self.unhook(entity);
                } else {
                    let mut hooked_pos = hooked.get_entity().pos.load();
                    hooked_pos.y += hooked.get_entity().get_eye_height() * 0.8;
                    entity.set_pos(hooked_pos);
                    return;
                }
            } else {
                self.unhook(entity);
            }
        }

        let mut velocity = entity.velocity.load();
        let start_pos = entity.pos.load();

        // Vanilla `FishingHook.tick` state machine: FLYING until the hook first meets
        // water, then BOBBING, springing toward the water surface (not a flat buoyancy
        // push, which launched the hook out of the water every few ticks).
        let block_pos = BlockPos(Vector3::new(
            start_pos.x.floor() as i32,
            start_pos.y.floor() as i32,
            start_pos.z.floor() as i32,
        ));
        let (fluid, fluid_state) = world.get_fluid_and_fluid_state(&block_pos);
        let water_height = if fluid.matches_type(&Fluid::WATER) {
            world.get_fluid_height(&block_pos, fluid, &fluid_state)
        } else {
            0.0
        };
        let in_water = water_height > 0.0;
        let bobbing = self.bobbing.load(Ordering::Relaxed);

        if bobbing {
            let mut offset =
                start_pos.y + velocity.y - f64::from(block_pos.0.y) - f64::from(water_height);
            if offset.abs() < 0.01 {
                offset += offset.signum() * 0.1;
            }
            let mut rng = rng();
            velocity = Vector3::new(
                velocity.x * 0.9,
                velocity.y - offset * f64::from(rng.random::<f32>()) * 0.2,
                velocity.z * 0.9,
            );
            // Vanilla open-water tracking: once a fish is lured or biting, the hook must
            // stay in open water (and not float out of the water for 10+ ticks) or the
            // wait no longer counts as open-water fishing. It re-arms between catches.
            if self.nibble.load(Ordering::Relaxed) > 0
                || self.time_until_hooked.load(Ordering::Relaxed) > 0
            {
                let open = self.open_water.load(Ordering::Relaxed)
                    && self.out_of_water_time.load(Ordering::Relaxed) < 10
                    && crate::world::loot::predicates::is_open_water_around(&world, &block_pos);
                self.open_water.store(open, Ordering::Relaxed);
            } else {
                self.open_water.store(true, Ordering::Relaxed);
            }
            let out_of_water = self.out_of_water_time.load(Ordering::Relaxed);
            self.out_of_water_time.store(
                if in_water {
                    (out_of_water - 1).max(0)
                } else {
                    (out_of_water + 1).min(10)
                },
                Ordering::Relaxed,
            );
            if in_water {
                if self.nibble.load(Ordering::Relaxed) > 0 {
                    // A biting fish tugs the hook down.
                    velocity.y -=
                        0.1 * f64::from(rng.random::<f32>()) * f64::from(rng.random::<f32>());
                }
                self.catching_fish(&world, entity);
            }
        } else {
            if in_water {
                entity.velocity.store(velocity.multiply(0.3, 0.2, 0.3));
                self.bobbing.store(true, Ordering::Relaxed);
                return;
            }
        }

        if !in_water {
            velocity.y -= Self::GRAVITY;
        }

        // Vanilla moves by the velocity and only then applies the 0.92 drag.
        let new_pos = start_pos.add(&velocity);
        entity.velocity.store(velocity.multiply(
            Self::AIR_INERTIA,
            Self::AIR_INERTIA,
            Self::AIR_INERTIA,
        ));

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
        // The hook's own hitbox is 0.25 wide, so half of that. 0.3 made any block
        // within a third of a block (lake banks, shallow beds) count as ground.
        .expand(0.125, 0.125, 0.125);

        // Basic block collision to stop bobber
        let (block_cols, _) = world.get_block_collisions(search_box, caller);
        if !block_cols.is_empty() {
            entity.velocity.store(Vector3::new(0.0, 0.0, 0.0));
            // A bobbing hook just stops against the bed or bank; only a hook still in
            // flight lands (vanilla `onGround`).
            if !bobbing {
                self.in_ground.store(true, Ordering::Relaxed);
            }
            return;
        }

        entity.set_pos(new_pos);

        // Vanilla only hooks entities while the hook is flying.
        if bobbing {
            return;
        }

        let candidates = world.get_entities_at_box(&search_box);
        for cand in candidates {
            if !self.owner.can_hit(&world, cand.get_entity())
                || cand.get_entity().entity_id == entity.entity_id
            {
                continue;
            }

            if is_projectile(cand.get_entity().entity_type) {
                continue;
            }

            let ebb = cand.get_entity().bounding_box.load().expand(0.3, 0.3, 0.3);
            if ebb.intersects(&search_box) {
                self.hooked_entity_id
                    .store(cand.get_entity().entity_id, Ordering::Relaxed);
                entity.set_synced_data(
                    rocketmc_data::tracked_data::fishing_bobber::HOOKED_ENTITY,
                    cand.get_entity().entity_id + 1,
                );
                return;
            }
        }
    }
}

impl EntityBase for FishingBobberEntity {
    fn get_projectile_owner(&self) -> Option<&ProjectileOwner> {
        Some(&self.owner)
    }

    fn entity_bedrock_spawn_metadata(
        &self,
    ) -> Option<rocketmc_protocol::bedrock::client::set_actor_data::SyncedActorDataList> {
        let mut meta =
            rocketmc_protocol::bedrock::client::set_actor_data::SyncedActorDataList::new();
        meta.set(
            rocketmc_protocol::bedrock::client::set_actor_data::entity_data_key::OWNER,
            rocketmc_protocol::bedrock::client::set_actor_data::MetadataValue::Int64(i64::from(
                self.owner
                    .get(&self.entity.world.load())
                    .map_or(0, |owner| owner.get_entity().entity_id),
            )),
        );
        Some(meta)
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
    fn on_hit(&self, _hit: ProjectileHit) {
        self.has_hit.store(true, Ordering::Relaxed);
    }

    fn tick(&self, caller: &dyn EntityBase, _server: &Server) {
        self.process_tick(caller);
    }
}
