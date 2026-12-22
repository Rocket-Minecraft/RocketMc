use crate::block::blocks::end_gateway::EndGatewayBlock;
use crate::entity::mob::spawn::{EntitySpawnReason, finalize_spawn};
use crate::entity::projectile::owner::ProjectileOwner;
use std::sync::atomic::AtomicBool;

use crate::entity::projectile::ProjectileHit;
use crate::{
    entity::{
        Entity, EntityBase, EntityType, mob::endermite::EndermiteEntity,
        projectile::ThrownItemEntity,
    },
    server::Server,
};
use rocketmc_data::Block;
use rocketmc_data::damage::DamageType;
use rocketmc_data::entity::{EntityPose, EntityStatus};
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_protocol::bedrock::server::actor_event::ActorEventID;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

const GRAVITY: f64 = 0.03;
const PARTICLE_COUNT: i32 = 32;
const ENDERMITE_SPAWN_CHANCE: f32 = 0.05;

pub struct EnderPearlEntity {
    pub thrown: ThrownItemEntity,
}

impl EnderPearlEntity {
    pub fn new(entity: Entity) -> Self {
        entity.set_velocity(Vector3::new(0.0, 0.1, 0.0));

        let thrown = ThrownItemEntity {
            entity,
            owner: ProjectileOwner::none(),
            collides_with_projectiles: false,
            has_hit: AtomicBool::new(false),
            gravity: GRAVITY,
        };

        Self { thrown }
    }

    pub fn new_shot(entity: Entity, shooter: &Entity) -> Self {
        let thrown = ThrownItemEntity::new(entity, shooter, GRAVITY);
        thrown.entity.set_velocity(Vector3::new(0.0, 0.1, 0.0));
        Self { thrown }
    }

    /// Vanilla `Entity.applyEffectsFromBlocks` for the one block a pearl must react to
    /// mid-flight: the end gateway. It has no collision, so the pearl flies straight
    /// through it, and the projectile tick never ran the blocks' inside callbacks, so
    /// nothing ever teleported the thrower. A pearl also moves ~1.5 blocks per tick, more
    /// than the 1x1x1 gateway, so every block along this tick's path is checked, not just
    /// the one the pearl ends up in.
    fn check_end_gateways(&self, caller: &dyn EntityBase, from: Vector3<f64>, to: Vector3<f64>) {
        let world = self.get_entity().world.load();
        let delta = to - from;
        let steps = ((delta.length() / 0.25).ceil() as i32).max(1);
        let mut last: Option<BlockPos> = None;
        for i in 0..=steps {
            let t = f64::from(i) / f64::from(steps);
            let point = from.add(&delta.multiply(t, t, t));
            let pos = BlockPos::floored(point.x, point.y, point.z);
            if last.is_some_and(|last| last.0 == pos.0) {
                continue;
            }
            last = Some(pos);
            if world.get_block(&pos) == &Block::END_GATEWAY {
                EndGatewayBlock::try_teleport_entity(&world, &pos, caller);
                return;
            }
        }
    }
}

impl EntityBase for EnderPearlEntity {
    fn get_projectile_owner(&self) -> Option<&ProjectileOwner> {
        Some(&self.thrown.owner)
    }

    fn tick(&self, caller: &dyn EntityBase, _server: &Server) {
        let entity = self.get_entity();
        let from = entity.pos.load();
        self.thrown.process_tick(caller);
        // A pearl that hit something this tick is already gone (and teleported its
        // thrower the normal way); otherwise look for a gateway along the path.
        if !entity.removed.load(std::sync::atomic::Ordering::Relaxed) {
            self.check_end_gateways(caller, from, entity.pos.load());
        }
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

    fn on_hit(&self, hit: ProjectileHit) {
        let entity = self.get_entity();
        let world = entity.world.load();

        let attacker = self.get_owner_entity();

        // Spawn portal particles at hit position
        let hit_pos = hit.hit_pos();
        for _ in 0..PARTICLE_COUNT {
            let offset = Vector3::new(
                rand::random::<f32>() as f64 - 0.5,
                rand::random::<f32>() as f64 * 2.0,
                rand::random::<f32>() as f64 - 0.5,
            );
            let speed = Vector3::new(
                rand::random::<f64>() - 0.5,
                0.0,
                rand::random::<f64>() - 0.5,
            );

            world.spawn_particle(
                hit_pos.add(&offset),
                Vector3::new(speed.x as f32, speed.y as f32, speed.z as f32),
                1.0,
                1,
                Particle::Portal,
            );
        }

        let teleport_pos = entity.last_pos.load();

        // Like vanilla, a zero hit from the pearl, credited to its thrower if any.
        if let ProjectileHit::Entity {
            entity: hit_entity,
            hit_pos,
            ..
        } = &hit
        {
            hit_entity.damage_with_context(
                &**hit_entity,
                0.0,
                DamageType::THROWN,
                Some(*hit_pos),
                Some(self),
                attacker.as_deref(),
            );
        }

        if let Some(owner) = attacker
            && owner.get_entity().is_alive()
            && owner.get_living_entity().is_none_or(|living| {
                living.health.load() > 0.0 && owner.get_entity().pose.load() != EntityPose::Sleeping
            })
        {
            let is_player = owner.get_player().is_some();
            if is_player {
                let should_spawn_endermite = rand::random::<f32>() < ENDERMITE_SPAWN_CHANCE;
                if world.should_spawn_monsters() && should_spawn_endermite {
                    let entity = Entity::new(
                        world.clone(),
                        owner.get_entity().pos.load(),
                        &EntityType::ENDERMITE,
                    );
                    entity.set_rotation(
                        owner.get_entity().yaw.load(),
                        owner.get_entity().pitch.load(),
                    );
                    let endermite = EndermiteEntity::new(entity);
                    finalize_spawn(
                        &(endermite.clone() as std::sync::Arc<dyn EntityBase>),
                        &world,
                        EntitySpawnReason::Triggered,
                        None,
                    );
                    world.spawn_entity(endermite);
                }
            }

            // PaperMC `disable-unloaded-chunk-enderpearl-exploit`: a pearl
            // landing in an unloaded chunk does not teleport its thrower.
            let chunk_unloaded = world.server.upgrade().is_some_and(|server| {
                server
                    .advanced_config
                    .exploits
                    .disable_unloaded_chunk_enderpearl_exploit
            }) && !world.is_loaded(&BlockPos::floored_v(teleport_pos));
            if !chunk_unloaded {
                // In vanilla, teleport handles everything including sound
                owner.teleport(
                    teleport_pos,
                    Some(owner.get_entity().yaw.load()),
                    Some(owner.get_entity().pitch.load()),
                    world.clone(),
                );

                // Play teleport sound at new position
                world.play_sound(
                    Sound::EntityPlayerTeleport,
                    SoundCategory::Players,
                    &teleport_pos,
                );

                if is_player {
                    owner.damage(
                        owner.as_ref(),
                        5.0,
                        rocketmc_data::damage::DamageType::ENDER_PEARL,
                    );
                }
            }
        }

        world.send_entity_status(entity, EntityStatus::Death, ActorEventID::Death);
    }
}
