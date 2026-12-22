use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};

use crossbeam::atomic::AtomicCell;
use rand::RngExt;
use rocketmc_data::Block;
use rocketmc_data::block_properties::{CreakingHeartLikeProperties, CreakingHeartState};
use rocketmc_data::entity::EntityType;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::world::BlockFlags;
use uuid::Uuid;

use crate::world::World;

use super::BlockEntity;

pub struct CreakingHeartBlockEntity {
    pub position: BlockPos,
    pub creaking_uuid: AtomicCell<Option<Uuid>>,
    check_ticks: AtomicI32,
}

impl BlockEntity for CreakingHeartBlockEntity {
    fn resource_location(&self) -> &'static str {
        Self::ID
    }

    fn get_position(&self) -> BlockPos {
        self.position
    }

    fn from_nbt(nbt: &rocketmc_nbt::compound::NbtCompound, position: BlockPos) -> Self
    where
        Self: Sized,
    {
        let creaking_uuid = nbt
            .get_uuid("creaking")
            .or_else(|| {
                nbt.get_string("creaking")
                    .and_then(|uuid_str| Uuid::parse_str(uuid_str).ok())
            })
            .or_else(|| {
                nbt.get_string("creaking_uuid")
                    .and_then(|uuid_str| Uuid::parse_str(uuid_str).ok())
            });
        Self {
            position,
            creaking_uuid: AtomicCell::new(creaking_uuid),
            check_ticks: AtomicI32::new(0),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        if let Some(uuid) = self.creaking_uuid.load() {
            nbt.put_uuid("creaking", uuid);
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        if let Some(uuid) = self.creaking_uuid.load() {
            nbt.put_uuid("creaking", uuid);
        }
        Some(nbt)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    /// Vanilla `CreakingHeartBlockEntity.serverTick`: a natural heart with valid logs is awake at
    /// night (and spawns its creaking when a player is within 32 blocks) and dormant by day.
    fn tick(&self, world: &Arc<World>) {
        if self.check_ticks.fetch_sub(1, Ordering::Relaxed) > 0 {
            return;
        }
        self.check_ticks
            .store(20 + rand::rng().random_range(0..5), Ordering::Relaxed);

        let pos = self.position;
        if world.get_block(&pos) != &Block::CREAKING_HEART {
            return;
        }
        let mut props = CreakingHeartLikeProperties::from_state_id(world.get_block_state_id(&pos));
        if !props.natural || props.creaking_heart_state == CreakingHeartState::Uprooted {
            return;
        }

        let night = world.is_dark_outside();
        let target = if night {
            CreakingHeartState::Awake
        } else {
            CreakingHeartState::Dormant
        };
        if props.creaking_heart_state != target {
            props.creaking_heart_state = target;
            world.set_block_state(
                &pos,
                props.to_state_id(&Block::CREAKING_HEART),
                BlockFlags::NOTIFY_ALL,
            );
        }

        // The current protector, if it is still alive.
        let existing = self
            .creaking_uuid
            .load()
            .and_then(|uuid| world.get_entity_by_uuid(uuid))
            .filter(|creaking| creaking.get_entity().is_alive());

        if !night {
            // Daytime: the protector crumbles.
            if let Some(creaking) = existing
                && let Some(creaking) = creaking
                    .cast_any()
                    .downcast_ref::<crate::entity::mob::creaking::CreakingEntity>(
                )
                && !creaking.is_tearing_down()
            {
                creaking.set_tearing_down();
            }
            return;
        }
        if existing.is_some() {
            return;
        }
        if world.level_info.load().difficulty == rocketmc_util::Difficulty::Peaceful {
            return;
        }
        let center = pos.to_centered_f64();
        if world.get_closest_player(center, 32.0).is_none() {
            return;
        }

        // Vanilla `spawnProtector`: up to 5 random spots around the heart.
        let mut rng = rand::rng();
        for _ in 0..5 {
            let spot = rocketmc_util::math::position::BlockPos::new(
                pos.0.x + rng.random_range(-16..=16),
                pos.0.y + rng.random_range(-8..=8),
                pos.0.z + rng.random_range(-16..=16),
            );
            let solid_below = world.get_block(&spot.down()) != &Block::AIR;
            if world.get_block(&spot) != &Block::AIR
                || world.get_block(&spot.up()) != &Block::AIR
                || !solid_below
            {
                continue;
            }

            let entity = crate::entity::r#type::from_type(
                &EntityType::CREAKING,
                rocketmc_util::math::vector3::Vector3::new(
                    f64::from(spot.0.x) + 0.5,
                    f64::from(spot.0.y),
                    f64::from(spot.0.z) + 0.5,
                ),
                world,
                Uuid::new_v4(),
            );
            let uuid = entity.get_entity().entity_uuid;
            if let Some(creaking) = entity
                .cast_any()
                .downcast_ref::<crate::entity::mob::creaking::CreakingEntity>()
            {
                creaking.set_transient(pos);
            }
            self.creaking_uuid.store(Some(uuid));
            world.spawn_entity(entity);
            world.play_sound(
                Sound::EntityCreakingSpawn,
                SoundCategory::Hostile,
                &spot.to_centered_f64(),
            );
            world.play_sound(
                Sound::BlockCreakingHeartSpawn,
                SoundCategory::Blocks,
                &center,
            );
            break;
        }
    }
}

impl CreakingHeartBlockEntity {
    pub const ID: &'static str = "minecraft:creaking_heart";

    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            creaking_uuid: AtomicCell::new(None),
            check_ticks: AtomicI32::new(0),
        }
    }

    pub fn is_protector(&self, creaking_uuid: Uuid) -> bool {
        self.creaking_uuid
            .load()
            .is_none_or(|uuid| uuid == creaking_uuid)
    }

    pub fn set_creaking_uuid(&self, uuid: Option<Uuid>) {
        self.creaking_uuid.store(uuid);
    }

    pub fn creaking_hurt(&self, world: &Arc<World>) {
        world.play_sound(
            Sound::BlockCreakingHeartHurt,
            SoundCategory::Blocks,
            &self.position.to_f64(),
        );
    }
}
