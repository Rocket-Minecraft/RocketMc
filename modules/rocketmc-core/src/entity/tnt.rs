use super::{Entity, EntityBase, living::LivingEntity};
use crate::server::Server;
use crate::world::{
    ExplosionDamageCalculator, ExplosionInteraction, UsedPortalDamageCalculator, World,
};
use core::f32;
use crossbeam::atomic::AtomicCell;
use rocketmc_data::Block;
use rocketmc_data::entity::EntityType;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::codec::var_int::VarInt;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::block::BlockStateCodec;
use std::{
    f64::consts::TAU,
    sync::{
        Arc,
        atomic::{
            AtomicBool, AtomicU32,
            Ordering::{self, Relaxed},
        },
    },
};

/// Vanilla `Entity.getAirDrag`, applied every tick.
const AIR_DRAG: f32 = 0.98;

/// Ticks between fuse re-syncs to clients, which count the fuse down on their own.
const FUSE_SYNC_INTERVAL: u32 = 5;

pub struct TNTEntity {
    entity: Entity,
    power: AtomicCell<f32>,
    fuse: AtomicU32,
    /// Vanilla `PrimedTnt.getBlockState`: the block this TNT renders as,
    /// synced through the block-state tracked data.
    block_state: AtomicCell<rocketmc_data::BlockStateId>,
    /// Vanilla `PrimedTnt.usedPortal`: set when the TNT moved through a
    /// portal; its explosion then cannot destroy portal blocks.
    used_portal: AtomicBool,
    /// Vanilla `PrimedTnt.owner`: whoever lit the fuse, credited for the explosion's damage.
    owner: std::sync::Mutex<Option<uuid::Uuid>>,
}

impl TNTEntity {
    /// Vanilla `PrimedTnt.DEFAULT_FUSE_TIME`.
    pub const DEFAULT_FUSE: u32 = 80;
    /// Vanilla `PrimedTnt.DEFAULT_EXPLOSION_POWER`.
    pub const DEFAULT_POWER: f32 = 4.0;

    pub const fn new(mut entity: Entity, power: f32, fuse: u32) -> Self {
        entity.blocks_building = true;
        Self {
            entity,
            power: AtomicCell::new(power),
            fuse: AtomicU32::new(fuse),
            block_state: AtomicCell::new(Block::TNT.default_state.id),
            used_portal: AtomicBool::new(false),
            owner: std::sync::Mutex::new(None),
        }
    }

    /// Records who lit this TNT.
    pub fn set_owner(&self, owner: Option<uuid::Uuid>) {
        *self
            .owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = owner;
    }

    /// Vanilla `PrimedTnt.setBlockState`.
    pub fn set_block_state(&self, id: rocketmc_data::BlockStateId) {
        self.block_state.store(id);
        self.entity.set_synced_data(
            rocketmc_data::tracked_data::tnt::BLOCK_STATE_ID,
            VarInt(i32::from(id.as_u16())),
        );
    }

    pub(crate) fn is_about_to_explode(&self) -> bool {
        self.fuse.load(Relaxed) <= 1
    }

    /// Vanilla primed-TNT constructor: block centre plus the random launch impulse.
    pub fn primed(world: &Arc<World>, position: &BlockPos, fuse: u32) -> Arc<Self> {
        let pos = Vector3::new(
            f64::from(position.0.x) + 0.5,
            f64::from(position.0.y),
            f64::from(position.0.z) + 0.5,
        );
        let entity = Entity::new(world.clone(), pos, &EntityType::TNT);
        let rot = rand::random::<f64>() * TAU;
        entity
            .velocity
            .store(Vector3::new(-rot.sin() * 0.02, 0.2, -rot.cos() * 0.02));
        Arc::new(Self::new(entity, Self::DEFAULT_POWER, fuse))
    }

    /// Vanilla `PrimedTnt.getRandomShortFuse`.
    #[must_use]
    pub fn random_short_fuse(fuse: u32) -> u32 {
        rand::random_range(0..(fuse / 4).max(1)) + fuse / 8
    }
}

impl EntityBase for TNTEntity {
    /// Vanilla `PrimedTnt.addAdditionalSaveData`. Without it a chunk reload resets a
    /// nearly-detonated fuse and the TNT explodes late.
    fn write_custom_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_short("fuse", self.fuse.load(Relaxed) as i16);
        let power = self.power.load();
        if (power - Self::DEFAULT_POWER).abs() > f32::EPSILON {
            nbt.put_float("explosion_power", power);
        }
        // Vanilla stores the block state with `BlockState.CODEC`.
        nbt.put_compound(
            "block_state",
            BlockStateCodec::state_to_nbt(self.block_state.load()),
        );
        if let Some(owner) = *self
            .owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            nbt.put_uuid("owner", owner);
        }
    }

    /// Vanilla `PrimedTnt.readAdditionalSaveData`.
    fn read_custom_nbt(&self, nbt: &NbtCompound) {
        let fuse = nbt
            .get_numeric_short("fuse")
            .map_or(Self::DEFAULT_FUSE, |fuse| fuse.max(0) as u32);
        self.fuse.store(fuse, Relaxed);
        self.power.store(
            nbt.get_numeric_float("explosion_power")
                .unwrap_or(Self::DEFAULT_POWER)
                .clamp(0.0, 128.0),
        );
        self.set_block_state(
            nbt.get_compound("block_state")
                .and_then(BlockStateCodec::state_from_nbt)
                .unwrap_or(Block::TNT.default_state.id),
        );
        self.set_owner(nbt.get_uuid("owner"));
    }

    fn tick(&self, caller: &dyn EntityBase, server: &Server) {
        let entity = &self.entity;

        let mut velo = entity.velocity.load();
        velo.y -= self.get_gravity();

        entity.move_entity(caller, velo);
        entity.tick_block_collisions(caller);

        // Read back what actually happened instead of reusing the pre-move value:
        // `move_entity` clamps on collision, and an explosion may have pushed us while we
        // were moving above. Air drag applies every tick, the ground factors on top of it.
        let drag = f64::from(AIR_DRAG);
        let velo = entity.velocity.load().multiply(drag, drag, drag);
        let velo = if entity.on_ground.load(Ordering::Relaxed) {
            velo.multiply(0.7, -0.5, 0.7)
        } else {
            velo
        };
        entity.velocity.store(velo);

        let fuse = self.fuse.load(Relaxed).saturating_sub(1);
        self.fuse.store(fuse, Relaxed);
        // The client counts the fuse down by itself exactly like the server does (vanilla
        // `PrimedTnt.tick` runs on both sides), so re-sending it every tick only floods
        // every viewer with one metadata packet per TNT per tick. A resync every few
        // ticks is plenty to keep the flashing in step.
        if fuse.is_multiple_of(FUSE_SYNC_INTERVAL) {
            entity.set_synced_data(
                rocketmc_data::tracked_data::tnt::FUSE_ID,
                VarInt(fuse as i32),
            );
        }

        if fuse == 0 {
            let world = entity.world.load_full();
            let explodes = world.level_info.load().game_rules.tnt_explodes;
            // Over this tick's detonation budget: stay primed and try again next tick.
            // Either the count or the time budget can defer it. This spreads a huge chain
            // reaction over several ticks instead of stalling one.
            if explodes
                && !world.try_reserve_tnt_explosion(
                    server.advanced_config.world.max_tnt_explosions_per_tick,
                    server.advanced_config.world.max_tnt_explosion_time_ms,
                )
            {
                return;
            }
            entity.remove();
            if explodes {
                // Vanilla `PrimedTnt.explode`: `getY(0.0625)`.
                let pos = entity.pos.load();
                let y = f64::from(entity.entity_type.dimension[1]).mul_add(0.0625, pos.y);
                let owner = *self
                    .owner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let cause = owner.and_then(|id| {
                    world.get_entity_by_uuid(id).or_else(|| {
                        world
                            .get_player_by_uuid(id)
                            .map(|player| player as Arc<dyn EntityBase>)
                    })
                });
                // Vanilla `PrimedTnt.USED_PORTAL_DAMAGE_CALCULATOR`: a TNT
                // that came through a portal cannot destroy portal blocks.
                let calculator = self.used_portal.load(Relaxed).then(|| {
                    Arc::new(UsedPortalDamageCalculator) as Arc<dyn ExplosionDamageCalculator>
                });
                world.explode_with_cause_and_calculator(
                    Vector3::new(pos.x, y, pos.z),
                    self.power.load(),
                    ExplosionInteraction::Tnt,
                    cause,
                    calculator,
                );
            }
        } else {
            entity.update_fluid_state(caller);
        }
    }

    fn init_data_tracker(&self) {
        self.entity.set_synced_data(
            rocketmc_data::tracked_data::tnt::FUSE_ID,
            VarInt(self.fuse.load(Relaxed) as i32),
        );
        self.set_block_state(self.block_state.load());
    }

    fn on_portal_teleport(&self) {
        // Vanilla `PrimedTnt.teleport(TeleportTransition)` sets `usedPortal`.
        self.used_portal.store(true, Relaxed);
    }

    fn get_entity(&self) -> &Entity {
        &self.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        None
    }

    fn get_gravity(&self) -> f64 {
        0.04
    }

    fn entity_bedrock_spawn_metadata(
        &self,
    ) -> Option<rocketmc_protocol::bedrock::client::set_actor_data::SyncedActorDataList> {
        let mut meta =
            rocketmc_protocol::bedrock::client::set_actor_data::SyncedActorDataList::new();
        let fuse = self.fuse.load(Ordering::Relaxed) as i32;
        meta.set(
            rocketmc_protocol::bedrock::client::set_actor_data::entity_data_key::FUSE_TIME,
            rocketmc_protocol::bedrock::client::set_actor_data::MetadataValue::Int(fuse),
        );
        Some(meta)
    }

    fn bedrock_y_offset(&self) -> f64 {
        0.49
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }
}
