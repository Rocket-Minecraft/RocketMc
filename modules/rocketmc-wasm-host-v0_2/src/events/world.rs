use std::sync::Arc;

use crate::{
    events::{
        ToFromWasmEvent, cleanup_event, consume_world, from_wasm_block_position,
        to_wasm_block_position,
    },
    rocketmc::plugin::event::{
        ChunkLoadEventData, ChunkSaveEventData, ChunkSendEventData, Event, SpawnChangeEventData,
        ThunderChangeEventData, WeatherChangeEventData, WorldLoadEventData, WorldUnloadEventData,
    },
};
use rocketmc_core::plugin::world::{
    chunk_load::ChunkLoad, chunk_save::ChunkSave, chunk_send::ChunkSend,
    spawn_change::SpawnChangeEvent,
};
use rocketmc_wasm_host_common::state::PluginHostState;

impl ToFromWasmEvent for SpawnChangeEvent {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        Event::SpawnChangeEvent(SpawnChangeEventData {
            target_world: world,
            previous_position: to_wasm_block_position(self.previous_position),
            previous_yaw: self.previous_yaw,
            previous_pitch: self.previous_pitch,
            new_position: to_wasm_block_position(self.new_position),
            new_yaw: self.new_yaw,
            new_pitch: self.new_pitch,
        })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::SpawnChangeEvent(data) => Self {
                world: consume_world(state, &data.target_world),
                previous_position: from_wasm_block_position(data.previous_position),
                previous_yaw: data.previous_yaw,
                previous_pitch: data.previous_pitch,
                new_position: from_wasm_block_position(data.new_position),
                new_yaw: data.new_yaw,
                new_pitch: data.new_pitch,
            },
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent for ChunkLoad {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        let (chunk_x, chunk_z) = (self.chunk.x, self.chunk.z);
        Event::ChunkLoadEvent(ChunkLoadEventData {
            target_world,
            chunk_x,
            chunk_z,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::ChunkLoadEvent(data) => {
                let world = consume_world(state, &data.target_world);
                let chunk_data = rocketmc_world::chunk::ChunkData {
                    section: rocketmc_world::chunk::ChunkSections::new(24, -64),
                    heightmap: std::sync::Mutex::new(
                        rocketmc_world::chunk::ChunkHeightmaps::default(),
                    ),
                    x: data.chunk_x,
                    z: data.chunk_z,
                    block_ticks: rocketmc_world::tick::scheduler::ChunkTickScheduler::default(),
                    fluid_ticks: rocketmc_world::tick::scheduler::ChunkTickScheduler::default(),
                    pending_block_entities: std::sync::Mutex::new(
                        std::collections::HashMap::default(),
                    ),
                    light_engine: std::sync::Mutex::new(
                        rocketmc_world::chunk::ChunkLight::default(),
                    ),
                    light_populated: std::sync::atomic::AtomicBool::new(false),
                    status: rocketmc_data::chunk::ChunkStatus::Empty,
                    blending_data: None,
                    dirty: std::sync::atomic::AtomicBool::new(false),
                    inhabited_time: std::sync::atomic::AtomicU64::new(0),
                    custom_data: std::sync::Mutex::new(rocketmc_nbt::compound::NbtCompound::new()),
                };
                Self {
                    world,
                    chunk: Arc::new(chunk_data),
                    cancelled: data.cancelled,
                }
            }
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent for ChunkSave {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        let (chunk_x, chunk_z) = (self.chunk.x, self.chunk.z);
        Event::ChunkSaveEvent(ChunkSaveEventData {
            target_world,
            chunk_x,
            chunk_z,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::ChunkSaveEvent(data) => {
                let world = consume_world(state, &data.target_world);
                let chunk_data = rocketmc_world::chunk::ChunkData {
                    section: rocketmc_world::chunk::ChunkSections::new(24, -64),
                    heightmap: std::sync::Mutex::new(
                        rocketmc_world::chunk::ChunkHeightmaps::default(),
                    ),
                    x: data.chunk_x,
                    z: data.chunk_z,
                    block_ticks: rocketmc_world::tick::scheduler::ChunkTickScheduler::default(),
                    fluid_ticks: rocketmc_world::tick::scheduler::ChunkTickScheduler::default(),
                    pending_block_entities: std::sync::Mutex::new(
                        std::collections::HashMap::default(),
                    ),
                    light_engine: std::sync::Mutex::new(
                        rocketmc_world::chunk::ChunkLight::default(),
                    ),
                    light_populated: std::sync::atomic::AtomicBool::new(false),
                    status: rocketmc_data::chunk::ChunkStatus::Empty,
                    blending_data: None,
                    dirty: std::sync::atomic::AtomicBool::new(false),
                    inhabited_time: std::sync::atomic::AtomicU64::new(0),
                    custom_data: std::sync::Mutex::new(rocketmc_nbt::compound::NbtCompound::new()),
                };
                Self {
                    world,
                    chunk: Arc::new(chunk_data),
                    cancelled: data.cancelled,
                }
            }
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent for ChunkSend {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        Event::ChunkSendEvent(ChunkSendEventData {
            target_world,
            chunk_x: self.chunk.x,
            chunk_z: self.chunk.z,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::ChunkSendEvent(data) => {
                let world = consume_world(state, &data.target_world);
                let chunk_data = rocketmc_world::chunk::ChunkData {
                    section: rocketmc_world::chunk::ChunkSections::new(24, -64),
                    heightmap: std::sync::Mutex::new(
                        rocketmc_world::chunk::ChunkHeightmaps::default(),
                    ),
                    x: data.chunk_x,
                    z: data.chunk_z,
                    block_ticks: rocketmc_world::tick::scheduler::ChunkTickScheduler::default(),
                    fluid_ticks: rocketmc_world::tick::scheduler::ChunkTickScheduler::default(),
                    pending_block_entities: std::sync::Mutex::new(
                        std::collections::HashMap::default(),
                    ),
                    light_engine: std::sync::Mutex::new(
                        rocketmc_world::chunk::ChunkLight::default(),
                    ),
                    light_populated: std::sync::atomic::AtomicBool::new(false),
                    status: rocketmc_data::chunk::ChunkStatus::Empty,
                    blending_data: None,
                    dirty: std::sync::atomic::AtomicBool::new(false),
                    inhabited_time: std::sync::atomic::AtomicU64::new(0),
                    custom_data: std::sync::Mutex::new(rocketmc_nbt::compound::NbtCompound::new()),
                };
                Self {
                    world,
                    chunk: Arc::new(chunk_data),
                    cancelled: data.cancelled,
                }
            }
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::weather_change::WeatherChangeEvent
{
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        Event::WeatherChangeEvent(WeatherChangeEventData {
            target_world,
            to_weather_state: self.to_weather_state,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::WeatherChangeEvent(data) => Self {
                world: consume_world(state, &data.target_world),
                to_weather_state: data.to_weather_state,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::weather_change::ThunderChangeEvent
{
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        Event::ThunderChangeEvent(ThunderChangeEventData {
            target_world,
            to_thunder_state: self.to_thunder_state,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::ThunderChangeEvent(data) => Self {
                world: consume_world(state, &data.target_world),
                to_thunder_state: data.to_thunder_state,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent for rocketmc_core::plugin::api::events::world::world_load::WorldLoadEvent {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        Event::WorldLoadEvent(WorldLoadEventData { target_world })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::WorldLoadEvent(data) => Self {
                world: consume_world(state, &data.target_world),
            },
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent for rocketmc_core::plugin::api::events::world::world_load::WorldUnloadEvent {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        Event::WorldUnloadEvent(WorldUnloadEventData {
            target_world,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::WorldUnloadEvent(data) => Self {
                world: consume_world(state, &data.target_world),
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::async_structure_generate::AsyncStructureGenerateEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::AsyncStructureGenerateEvent(crate::rocketmc::plugin::event::AsyncStructureGenerateEventData {
            world_name: self.world_name.clone(),
            structure_name: self.structure_name.clone(),
            pos: to_wasm_block_position(self.pos),
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::AsyncStructureGenerateEvent(data) => Self {
                world_name: data.world_name,
                structure_name: data.structure_name,
                pos: from_wasm_block_position(data.pos),
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::AsyncStructureGenerateEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::async_structure_spawn::AsyncStructureSpawnEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::AsyncStructureSpawnEvent(
            crate::rocketmc::plugin::event::AsyncStructureSpawnEventData {
                world_name: self.world_name.clone(),
                structure_name: self.structure_name.clone(),
                pos: to_wasm_block_position(self.pos),
                cancelled: self.cancelled,
            },
        )
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::AsyncStructureSpawnEvent(data) => Self {
                world_name: data.world_name,
                structure_name: data.structure_name,
                pos: from_wasm_block_position(data.pos),
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::AsyncStructureSpawnEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::chunk_populate::ChunkPopulateEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::ChunkPopulateEvent(crate::rocketmc::plugin::event::ChunkPopulateEventData {
            chunk_x: self.chunk_pos.x,
            chunk_z: self.chunk_pos.y,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::ChunkPopulateEvent(data) => Self {
                chunk_pos: rocketmc_util::math::vector2::Vector2::new(data.chunk_x, data.chunk_z),
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::ChunkPopulateEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent for rocketmc_core::plugin::api::events::world::chunk_unload::ChunkUnloadEvent {
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::ChunkUnloadEvent(crate::rocketmc::plugin::event::ChunkUnloadEventData {
            chunk_x: self.chunk_pos.x,
            chunk_z: self.chunk_pos.y,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::ChunkUnloadEvent(data) => Self {
                chunk_pos: rocketmc_util::math::vector2::Vector2::new(data.chunk_x, data.chunk_z),
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::ChunkUnloadEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::entities_load::EntitiesLoadEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::EntitiesLoadEvent(crate::rocketmc::plugin::event::EntitiesLoadEventData {
            chunk_x: self.chunk_pos.x,
            chunk_z: self.chunk_pos.y,
            entity_count: self.entity_count as u32,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::EntitiesLoadEvent(data) => Self {
                chunk_pos: rocketmc_util::math::vector2::Vector2::new(data.chunk_x, data.chunk_z),
                entity_count: data.entity_count as usize,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::EntitiesLoadEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::entities_unload::EntitiesUnloadEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::EntitiesUnloadEvent(crate::rocketmc::plugin::event::EntitiesUnloadEventData {
            chunk_x: self.chunk_pos.x,
            chunk_z: self.chunk_pos.y,
            entity_count: self.entity_count as u32,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::EntitiesUnloadEvent(data) => Self {
                chunk_pos: rocketmc_util::math::vector2::Vector2::new(data.chunk_x, data.chunk_z),
                entity_count: data.entity_count as usize,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::EntitiesUnloadEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent for rocketmc_core::plugin::api::events::world::generic_game::GenericGameEvent {
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::GenericGameEvent(crate::rocketmc::plugin::event::GenericGameEventData {
            event_id: self.event_key.clone(),
            pos: (self.position.x, self.position.y, self.position.z),
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::GenericGameEvent(data) => Self {
                event_key: data.event_id,
                position: rocketmc_util::math::vector3::Vector3::new(
                    data.pos.0, data.pos.1, data.pos.2,
                ),
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::GenericGameEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::loot_generate::LootGenerateEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::LootGenerateEvent(crate::rocketmc::plugin::event::LootGenerateEventData {
            loot_table: self.loot_table.clone(),
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::LootGenerateEvent(data) => Self {
                loot_table: data.loot_table,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::LootGenerateEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::portal_create::PortalCreateEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::PortalCreateEvent(crate::rocketmc::plugin::event::PortalCreateEventData {
            pos: to_wasm_block_position(self.block_pos),
            portal_type: format!("{:?}", self.portal_type),
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::PortalCreateEvent(data) => Self {
                block_pos: from_wasm_block_position(data.pos),
                portal_type: match data.portal_type.as_str() {
                    "Nether" => {
                        rocketmc_core::plugin::api::events::world::portal_create::PortalType::Nether
                    }
                    "End" => {
                        rocketmc_core::plugin::api::events::world::portal_create::PortalType::End
                    }
                    _ => {
                        rocketmc_core::plugin::api::events::world::portal_create::PortalType::Custom
                    }
                },
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::PortalCreateEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::structure_grow::StructureGrowEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::StructureGrowEvent(crate::rocketmc::plugin::event::StructureGrowEventData {
            pos: to_wasm_block_position(self.block_pos),
            species: format!("{:?}", self.species),
            bone_meal: self.bone_meal,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::StructureGrowEvent(data) => Self {
                block_pos: from_wasm_block_position(data.pos),
                species: match data.species.as_str() {
                    "Oak" => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Oak,
                    "Spruce" => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Spruce,
                    "Birch" => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Birch,
                    "Jungle" => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Jungle,
                    "Acacia" => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Acacia,
                    "DarkOak" => {
                        rocketmc_core::plugin::api::events::world::structure_grow::TreeType::DarkOak
                    }
                    "Mangrove" => {
                        rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Mangrove
                    }
                    "Cherry" => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Cherry,
                    "Poplar" => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Poplar,
                    "Azalea" => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Azalea,
                    "BrownMushroom" => {
                        rocketmc_core::plugin::api::events::world::structure_grow::TreeType::BrownMushroom
                    }
                    "RedMushroom" => {
                        rocketmc_core::plugin::api::events::world::structure_grow::TreeType::RedMushroom
                    }
                    _ => rocketmc_core::plugin::api::events::world::structure_grow::TreeType::Custom,
                },
                bone_meal: data.bone_meal,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::StructureGrowEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent for rocketmc_core::plugin::api::events::world::time_skip::TimeSkipEvent {
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::TimeSkipEvent(crate::rocketmc::plugin::event::TimeSkipEventData {
            skip_amount: self.skip_amount,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::TimeSkipEvent(data) => Self {
                skip_amount: data.skip_amount,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::TimeSkipEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent for rocketmc_core::plugin::api::events::world::world_init::WorldInitEvent {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        Event::WorldInitEvent(crate::rocketmc::plugin::event::WorldInitEventData { target_world })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::WorldInitEvent(data) => Self {
                world: consume_world(state, &data.target_world),
            },
            _ => panic!("unexpected event type"),
        }
    }
}

impl ToFromWasmEvent for rocketmc_core::plugin::api::events::world::world_save::WorldSaveEvent {
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::WorldSaveEvent(crate::rocketmc::plugin::event::WorldSaveEventData {
            world_name: self.world_name.clone(),
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::WorldSaveEvent(data) => Self {
                world_name: data.world_name,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::WorldSaveEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

impl ToFromWasmEvent
    for rocketmc_core::plugin::api::events::world::lightning_strike::LightningStrikeEvent
{
    fn to_wasm_event(&self, _state: &mut PluginHostState) -> Event {
        Event::LightningStrikeEvent(crate::rocketmc::plugin::event::LightningStrikeEventData {
            position: crate::events::to_wasm_position(self.position),
            is_effect: self.is_effect,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, _state: &mut PluginHostState) -> Self {
        match event {
            Event::LightningStrikeEvent(data) => Self {
                position: crate::events::from_wasm_position(data.position),
                is_effect: data.is_effect,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }

    fn apply_wasm_event(&mut self, event: Event, state: &mut PluginHostState) {
        cleanup_event(&event, state);
        if let Event::LightningStrikeEvent(data) = event {
            self.cancelled = data.cancelled;
        }
    }
}

use crate::rocketmc::plugin::event::{
    WorldBorderChangeEventData, WorldBorderChangeType as WitBorderChangeType,
    WorldBorderSettings as WitBorderSettings,
};
use rocketmc_core::plugin::api::events::world::world_border_change::{
    WorldBorderChangeEvent, WorldBorderChangeType, WorldBorderSettings,
};

const fn to_wit_border_change_type(change_type: WorldBorderChangeType) -> WitBorderChangeType {
    match change_type {
        WorldBorderChangeType::Center => WitBorderChangeType::Center,
        WorldBorderChangeType::Size => WitBorderChangeType::Size,
        WorldBorderChangeType::WarningDistance => WitBorderChangeType::WarningDistance,
        WorldBorderChangeType::WarningTime => WitBorderChangeType::WarningTime,
        WorldBorderChangeType::DamageBuffer => WitBorderChangeType::DamageBuffer,
        WorldBorderChangeType::DamageAmount => WitBorderChangeType::DamageAmount,
        WorldBorderChangeType::Reset => WitBorderChangeType::Reset,
    }
}

const fn from_wit_border_change_type(change_type: WitBorderChangeType) -> WorldBorderChangeType {
    match change_type {
        WitBorderChangeType::Center => WorldBorderChangeType::Center,
        WitBorderChangeType::Size => WorldBorderChangeType::Size,
        WitBorderChangeType::WarningDistance => WorldBorderChangeType::WarningDistance,
        WitBorderChangeType::WarningTime => WorldBorderChangeType::WarningTime,
        WitBorderChangeType::DamageBuffer => WorldBorderChangeType::DamageBuffer,
        WitBorderChangeType::DamageAmount => WorldBorderChangeType::DamageAmount,
        WitBorderChangeType::Reset => WorldBorderChangeType::Reset,
    }
}

const fn to_wit_border_settings(settings: &WorldBorderSettings) -> WitBorderSettings {
    WitBorderSettings {
        center_x: settings.center_x,
        center_z: settings.center_z,
        diameter: settings.diameter,
        warning_distance: settings.warning_distance,
        warning_time: settings.warning_time,
        damage_buffer: settings.damage_buffer,
        damage_amount: settings.damage_amount,
    }
}

const fn from_wit_border_settings(settings: &WitBorderSettings) -> WorldBorderSettings {
    WorldBorderSettings {
        center_x: settings.center_x,
        center_z: settings.center_z,
        diameter: settings.diameter,
        warning_distance: settings.warning_distance,
        warning_time: settings.warning_time,
        damage_buffer: settings.damage_buffer,
        damage_amount: settings.damage_amount,
    }
}

impl ToFromWasmEvent for WorldBorderChangeEvent {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> Event {
        let target_world = state
            .add(self.world.clone())
            .expect("failed to add world resource");

        Event::WorldBorderChangeEvent(WorldBorderChangeEventData {
            target_world,
            change_type: to_wit_border_change_type(self.change_type),
            old_settings: to_wit_border_settings(&self.old_settings),
            new_settings: to_wit_border_settings(&self.new_settings),
            lerp_millis: self.lerp_millis,
            cancelled: self.cancelled,
        })
    }

    fn from_wasm_event(event: Event, state: &mut PluginHostState) -> Self {
        match event {
            Event::WorldBorderChangeEvent(data) => Self {
                world: consume_world(state, &data.target_world),
                change_type: from_wit_border_change_type(data.change_type),
                old_settings: from_wit_border_settings(&data.old_settings),
                new_settings: from_wit_border_settings(&data.new_settings),
                lerp_millis: data.lerp_millis,
                cancelled: data.cancelled,
            },
            _ => panic!("unexpected event type"),
        }
    }
}
