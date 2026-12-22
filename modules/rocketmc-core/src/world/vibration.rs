//! Vanilla `VibrationSystem` for sculk sensors: the selected in-flight
//! vibration and the `VibrationSelector` candidate competing for it.

use std::sync::{Mutex, MutexGuard};

use rocketmc_data::{
    game_event::{GameEvent, PositionSourceType},
    particle::Particle,
};
use rocketmc_nbt::{compound::NbtCompound, tag::NbtTag};
use rocketmc_protocol::{codec::var_int::VarInt, java::client::play::CParticle, ser::WritingError};
use rocketmc_util::math::{position::BlockPos, vector3::Vector3};
use uuid::Uuid;

use super::World;
use crate::entity::EntityBase;

/// How far away players still receive vibration particles
/// (vanilla `ServerLevel.sendParticles` broadcast range).
const PARTICLE_SEND_DISTANCE: f64 = 32.0;

/// Vanilla `SculkSensorBlockEntity.VibrationUser.LISTENER_RANGE`.
pub const SCULK_SENSOR_LISTENER_RANGE: i32 = 8;
/// Vanilla `CalibratedSculkSensorBlockEntity.VibrationUser.getListenerRadius`.
pub const CALIBRATED_SCULK_SENSOR_LISTENER_RANGE: i32 = 16;

/// Vanilla `VibrationSystem.VIBRATION_FREQUENCY_FOR_EVENT`, for the events
/// sculk sensors listen to. `None` means the sensor ignores the event.
#[must_use]
pub const fn vibration_frequency(event: GameEvent) -> Option<u8> {
    // Vanilla 26.3 `VibrationSystem.VIBRATION_FREQUENCY_FOR_EVENT` (decompile
    // checked): every event with a frequency lives here; anything else
    // (shriek, explode handled below) returns 0 and is not a vibration.
    Some(match event {
        GameEvent::Step | GameEvent::Swim | GameEvent::Flap => 1,
        GameEvent::ProjectileLand
        | GameEvent::HitGround
        | GameEvent::Splash
        | GameEvent::Bounce => 2,
        GameEvent::ItemInteractFinish | GameEvent::ProjectileShoot | GameEvent::InstrumentPlay => 3,
        GameEvent::EntityAction | GameEvent::ElytraGlide | GameEvent::Unequip => 4,
        GameEvent::EntityDismount | GameEvent::Equip => 5,
        GameEvent::EntityInteract | GameEvent::Shear | GameEvent::EntityMount => 6,
        GameEvent::EntityDamage => 7,
        GameEvent::Drink | GameEvent::Eat => 8,
        GameEvent::ContainerClose
        | GameEvent::BlockClose
        | GameEvent::BlockDeactivate
        | GameEvent::BlockDetach => 9,
        GameEvent::ContainerOpen
        | GameEvent::BlockOpen
        | GameEvent::BlockActivate
        | GameEvent::BlockAttach
        | GameEvent::PrimeFuse
        | GameEvent::NoteBlockPlay => 10,
        GameEvent::BlockChange => 11,
        GameEvent::BlockDestroy | GameEvent::FluidPickup => 12,
        GameEvent::BlockPlace | GameEvent::FluidPlace => 13,
        GameEvent::EntityPlace | GameEvent::LightningStrike | GameEvent::Teleport => 14,
        GameEvent::EntityDie | GameEvent::Explode => 15,
        GameEvent::Resonate1 => 1,
        GameEvent::Resonate2 => 2,
        GameEvent::Resonate3 => 3,
        GameEvent::Resonate4 => 4,
        GameEvent::Resonate5 => 5,
        GameEvent::Resonate6 => 6,
        GameEvent::Resonate7 => 7,
        GameEvent::Resonate8 => 8,
        GameEvent::Resonate9 => 9,
        GameEvent::Resonate10 => 10,
        GameEvent::Resonate11 => 11,
        GameEvent::Resonate12 => 12,
        GameEvent::Resonate13 => 13,
        GameEvent::Resonate14 => 14,
        GameEvent::Resonate15 => 15,
        _ => return None,
    })
}

/// Vanilla `VibrationInfo`: the event that caused a vibration, where it
/// happened and how far it travels.
#[derive(Clone)]
pub struct VibrationInfo {
    pub event: GameEvent,
    pub distance: f32,
    pub pos: Vector3<f64>,
    pub source: Option<Uuid>,
}

impl VibrationInfo {
    #[must_use]
    pub fn read_nbt(nbt: &NbtCompound) -> Option<Self> {
        let event = GameEvent::from_name(nbt.get_string("game_event")?)?;
        let distance = nbt.get_float("distance")?;
        let pos = nbt.get_list("pos")?;
        if pos.len() != 3 || !distance.is_finite() || distance < 0.0 {
            return None;
        }
        let pos = Vector3::new(
            pos[0].extract_double()?,
            pos[1].extract_double()?,
            pos[2].extract_double()?,
        );
        if !pos.x.is_finite() || !pos.y.is_finite() || !pos.z.is_finite() {
            return None;
        }
        Some(Self {
            event,
            distance,
            pos,
            source: nbt.get_uuid("source"),
        })
    }

    #[must_use]
    pub fn write_nbt(&self) -> NbtCompound {
        let mut nbt = NbtCompound::new();
        nbt.put_string("game_event", format!("minecraft:{}", self.event.name()));
        nbt.put_float("distance", self.distance);
        nbt.put_list(
            "pos",
            vec![
                NbtTag::Double(self.pos.x),
                NbtTag::Double(self.pos.y),
                NbtTag::Double(self.pos.z),
            ],
        );
        if let Some(source) = self.source {
            nbt.put_uuid("source", source);
        }
        nbt
    }
}

/// Vanilla `VibrationSystem.Data`: the in-flight vibration, the selector's
/// current candidate and the remaining travel time in ticks. Saved under the
/// `listener` NBT key.
#[derive(Default)]
pub struct VibrationData {
    pub current: Option<VibrationInfo>,
    pub candidate: Option<(VibrationInfo, i64)>,
    pub delay: i32,
}

impl VibrationData {
    /// An empty state, like vanilla's `new VibrationSystem.Data()`.
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            current: None,
            candidate: None,
            delay: 0,
        }
    }

    pub fn read_nbt(nbt: &NbtCompound) -> Self {
        let Some(selector) = nbt.get_compound("selector") else {
            return Self::default();
        };
        let Some(tick) = selector.get_long("tick") else {
            return Self::default();
        };
        let delay = nbt.get_int("event_delay").unwrap_or(0);
        if delay < 0 {
            return Self::default();
        }
        Self {
            current: nbt.get_compound("event").and_then(VibrationInfo::read_nbt),
            candidate: selector
                .get_compound("event")
                .and_then(VibrationInfo::read_nbt)
                .map(|event| (event, tick)),
            delay,
        }
    }

    #[must_use]
    pub fn write_nbt(&self) -> NbtCompound {
        let mut nbt = NbtCompound::new();
        if let Some(event) = &self.current {
            nbt.put_compound("event", event.write_nbt());
        }
        let mut selector = NbtCompound::new();
        selector.put_long(
            "tick",
            self.candidate.as_ref().map_or(-1, |(_, tick)| *tick),
        );
        if let Some((event, _)) = &self.candidate {
            selector.put_compound("event", event.write_nbt());
        }
        nbt.put_compound("selector", selector);
        nbt.put_int("event_delay", self.delay);
        nbt
    }

    /// Vanilla `VibrationSelector.addCandidate`: only events recorded on the
    /// same tick compete, the closest one wins and ties go to the higher
    /// vibration frequency.
    pub fn add_candidate(&mut self, info: VibrationInfo, tick: i64) {
        if self
            .candidate
            .as_ref()
            .is_none_or(|(previous, previous_tick)| {
                *previous_tick == tick
                    && (info.distance < previous.distance
                        || (info.distance == previous.distance
                            && vibration_frequency(info.event)
                                > vibration_frequency(previous.event)))
            })
        {
            self.candidate = Some((info, tick));
        }
    }

    /// Vanilla `VibrationSystem.Ticker.trySelectAndScheduleVibration`: the
    /// chosen candidate starts travelling on the tick after it was recorded,
    /// delayed by its distance in ticks. Returns it for the particle.
    pub fn select(&mut self, world_age: i64) -> Option<VibrationInfo> {
        if self.current.is_some()
            || self
                .candidate
                .as_ref()
                .is_none_or(|(_, tick)| *tick >= world_age)
        {
            return None;
        }
        let (info, _) = self.candidate.take()?;
        self.delay = info.distance.floor() as i32;
        self.current = Some(info.clone());
        Some(info)
    }

    /// Vanilla `VibrationSystem.Ticker.tick`: counts the travel time down and
    /// returns the vibration once it arrives.
    pub fn tick_travel(&mut self) -> Option<VibrationInfo> {
        self.current.as_ref()?;
        self.delay = (self.delay - 1).max(0);
        if self.delay == 0 {
            self.current.take()
        } else {
            None
        }
    }
}

/// Vanilla `VibrationSystem.getRedstoneStrengthForDistance`.
#[must_use]
pub fn redstone_strength_for_distance(distance: f32, listener_radius: i32) -> u8 {
    let power_scale = 15.0 / listener_radius as f32;
    (15 - (power_scale * distance).floor() as i32).max(1) as u8
}

/// Vanilla `VibrationSystem.Listener.distanceBetweenInBlocks`.
#[must_use]
pub fn distance_between_in_blocks(origin: &BlockPos, destination: &BlockPos) -> f32 {
    (origin.squared_distance(destination) as f32).sqrt()
}

fn block_destination_payload(position: &BlockPos, delay: i32) -> Result<Vec<u8>, WritingError> {
    let mut payload = Vec::new();
    VarInt(PositionSourceType::Block.to_id()).encode(&mut payload)?;
    // Vanilla `FriendlyByteBuf.writeBlockPos` writes the packed 64-bit form.
    let packed = ((i64::from(position.0.x) & 0x3FF_FFFF) << 38)
        | ((i64::from(position.0.z) & 0x3FF_FFFF) << 12)
        | (i64::from(position.0.y) & 0xFFF);
    payload.extend_from_slice(&packed.to_be_bytes());
    VarInt(delay).encode(&mut payload)?;
    Ok(payload)
}

/// Vanilla `ServerLevel.sendParticles` with a `VibrationParticleOption`
/// whose destination is the sensor block.
fn send_vibration_particle(
    world: &World,
    listener: &BlockPos,
    origin: Vector3<f64>,
    delay: i32,
) -> bool {
    let Ok(payload) = block_destination_payload(listener, delay) else {
        return false;
    };
    let packet = CParticle::new(
        false,
        false,
        origin,
        Vector3::new(0.0, 0.0, 0.0),
        0.0,
        1,
        VarInt(i32::from(Particle::Vibration.to_id())),
        &payload,
    );
    let mut sent = false;
    for player in world.players.load().iter() {
        if player.position().squared_distance_to_vec(&origin)
            <= PARTICLE_SEND_DISTANCE * PARTICLE_SEND_DISTANCE
        {
            player.try_send_client_packet(&packet);
            sent = true;
        }
    }
    sent
}

/// Vanilla `VibrationSystem.Ticker.tick` for a sculk sensor block entity:
/// selects the chosen candidate, counts down its travel time and activates
/// the sensor when the vibration arrives.
pub fn tick_sculk_sensor(
    world: &std::sync::Arc<World>,
    position: &BlockPos,
    vibration: &Mutex<VibrationData>,
    listener_radius: i32,
) {
    let mut data: MutexGuard<'_, VibrationData> = vibration
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(selected) = data.select(world.get_world_age()) {
        send_vibration_particle(world, position, selected.pos, data.delay);
    }
    let Some(received) = data.tick_travel() else {
        return;
    };
    drop(data);

    // Vanilla `SculkSensorBlockEntity.VibrationUser.onReceiveVibration`.
    let Some(frequency) = vibration_frequency(received.event) else {
        return;
    };
    let origin = BlockPos::floored_v(received.pos);
    let receiving_distance = distance_between_in_blocks(&origin, position);
    let power = redstone_strength_for_distance(receiving_distance, listener_radius);
    let block = world.get_block(position);
    // Vanilla passes the vibration's source entity into the game event, where
    // sculk shriekers pick it up (`SculkSensorBlock.activate`).
    let source = received
        .source
        .and_then(|uuid| vibration_source(world, uuid));
    let trigger = crate::block::blocks::redstone::sculk_sensor::SculkSensorBlock::trigger;
    trigger(world, position, block, power, frequency, source.as_deref());
}

/// Vanilla `VibrationSystem.Ticker.tick` for a sculk shrieker block entity:
/// like the sensor tick, but when the vibration arrives the shrieker shrieks
/// (vanilla `SculkShriekerBlockEntity.VibrationUser.onReceiveVibration` ->
/// `tryShriek`) instead of producing a redstone signal.
pub fn tick_sculk_shrieker(
    world: &std::sync::Arc<World>,
    position: &BlockPos,
    vibration: &Mutex<VibrationData>,
) {
    let mut data: MutexGuard<'_, VibrationData> = vibration
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(selected) = data.select(world.get_world_age()) {
        send_vibration_particle(world, position, selected.pos, data.delay);
    }
    let Some(received) = data.tick_travel() else {
        return;
    };
    drop(data);

    // Vanilla `SculkShriekerBlockEntity.tryGetPlayer`: the vibration only
    // makes the shrieker shriek when a player caused it (directly, as a
    // passenger, as a projectile's owner or as a thrown item's owner).
    let Some(source) = received
        .source
        .and_then(|uuid| vibration_source(world, uuid))
    else {
        return;
    };
    let Some(player) = try_get_player(world, source.as_ref()) else {
        return;
    };
    crate::block::blocks::sculk::sculk_shrieker::SculkShriekerBlock::try_shriek(
        world, position, &player,
    );
}

/// Vanilla `SculkShriekerBlockEntity.tryGetPlayer`.
pub fn try_get_player(
    world: &World,
    entity: &dyn crate::entity::EntityBase,
) -> Option<std::sync::Arc<crate::entity::player::Player>> {
    if let Some(player) = entity.get_player() {
        return world.get_player_by_id(player.get_entity().entity_id);
    }
    if let Some(passenger) = entity.get_controlling_passenger()
        && let Some(player) = passenger.get_player()
    {
        return world.get_player_by_id(player.get_entity().entity_id);
    }
    if let Some(owner_uuid) = entity
        .get_projectile_owner()
        .and_then(super::super::entity::projectile::owner::ProjectileOwner::owner_uuid)
    {
        return world.get_player_by_uuid(owner_uuid);
    }
    if let Some(owner) = entity.get_owner_entity()
        && let Some(player) = owner.get_player()
    {
        return world.get_player_by_id(player.get_entity().entity_id);
    }
    None
}

/// Locks the vibration data of a sculk sensor block entity, if it is one.
pub fn sensor_vibration_data(
    entity: &std::sync::Arc<dyn crate::block::entities::BlockEntity>,
) -> Option<MutexGuard<'_, VibrationData>> {
    use crate::block::entities::calibrated_sculk_sensor::CalibratedSculkSensorBlockEntity;
    use crate::block::entities::sculk_sensor::SculkSensorBlockEntity;

    let any = entity.as_any();
    if let Some(sensor) = any.downcast_ref::<SculkSensorBlockEntity>() {
        return Some(
            sensor
                .vibration
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }
    if let Some(sensor) = any.downcast_ref::<CalibratedSculkSensorBlockEntity>() {
        return Some(
            sensor
                .vibration
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closer_candidate_wins_and_ties_go_to_the_higher_frequency() {
        let mut data = VibrationData::default();
        data.add_candidate(
            VibrationInfo {
                event: GameEvent::Step,
                distance: 4.0,
                pos: Vector3::new(0.0, 64.0, 0.0),
                source: None,
            },
            100,
        );
        // A candidate from an earlier tick is never replaced.
        data.add_candidate(
            VibrationInfo {
                event: GameEvent::Step,
                distance: 1.0,
                pos: Vector3::new(0.0, 64.0, 0.0),
                source: None,
            },
            99,
        );
        assert_eq!(data.candidate.as_ref().map(|(_, tick)| *tick), Some(100));

        // Same tick, closer wins.
        data.add_candidate(
            VibrationInfo {
                event: GameEvent::Step,
                distance: 2.0,
                pos: Vector3::new(0.0, 64.0, 0.0),
                source: None,
            },
            100,
        );
        assert_eq!(
            data.candidate.as_ref().map(|(info, _)| info.distance),
            Some(2.0)
        );

        // Same tick, same distance, higher frequency wins.
        data.add_candidate(
            VibrationInfo {
                event: GameEvent::BlockPlace,
                distance: 2.0,
                pos: Vector3::new(0.0, 64.0, 0.0),
                source: None,
            },
            100,
        );
        assert_eq!(
            data.candidate.as_ref().map(|(info, _)| info.event),
            Some(GameEvent::BlockPlace)
        );

        // Same tick, same distance, lower frequency does not win.
        data.add_candidate(
            VibrationInfo {
                event: GameEvent::Step,
                distance: 2.0,
                pos: Vector3::new(0.0, 64.0, 0.0),
                source: None,
            },
            100,
        );
        assert_eq!(
            data.candidate.as_ref().map(|(info, _)| info.event),
            Some(GameEvent::BlockPlace)
        );
    }

    #[test]
    fn candidate_travels_on_the_next_tick_and_arrives_after_its_distance() {
        let mut data = VibrationData::default();
        data.add_candidate(
            VibrationInfo {
                event: GameEvent::Step,
                distance: 3.0,
                pos: Vector3::new(0.0, 64.0, 0.0),
                source: None,
            },
            100,
        );
        // Not chosen on the tick it was recorded on.
        assert!(data.select(100).is_none());
        // Chosen on the next tick, travel time is the floored distance.
        assert!(data.select(101).is_some());
        assert_eq!(data.delay, 3);
        // Two ticks of travel, then arrival.
        assert!(data.tick_travel().is_none());
        assert!(data.tick_travel().is_none());
        assert!(data.tick_travel().is_some());
        assert!(data.current.is_none());
    }
}

/// Looks up a vibration's source entity. Players are kept apart from the general entity index,
/// so they are tried first; without this a player-caused vibration never found its source and
/// shriekers never shrieked for players.
fn vibration_source(
    world: &std::sync::Arc<World>,
    uuid: uuid::Uuid,
) -> Option<std::sync::Arc<dyn crate::entity::EntityBase>> {
    world
        .get_player_by_uuid(uuid)
        .map(|player| player as std::sync::Arc<dyn crate::entity::EntityBase>)
        .or_else(|| world.get_entity_by_uuid(uuid))
}
