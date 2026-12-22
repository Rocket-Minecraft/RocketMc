use std::{any::Any, sync::Arc};

use rocketmc_data::{Block, entity::EntityType};
use rocketmc_inventory::screen_handler::ClickType;
use rocketmc_protocol::java::server::play::ActionType;
use rocketmc_util::{
    GameMode, Hand,
    math::{position::BlockPos, vector3::Vector3},
};
use wasmtime::component::Resource;

use crate::rocketmc;
use rocketmc_core::{
    entity::player::Player,
    plugin::{BoxFuture, EventHandler, Payload},
    server::Server,
    world::World,
};
use rocketmc_wasm_host_common::{plugin::WasmPlugin, state::PluginHostState};

pub mod block;
pub mod cleanup;
pub mod dialog;
pub mod enchantment;
pub mod entity;
pub mod hanging;
pub mod inventory;
pub mod player;
pub mod raid;
pub mod server;
pub mod vehicle;
pub mod world;

pub use cleanup::*;

impl rocketmc::plugin::event::Host for PluginHostState {}

pub struct WasmPluginEventHandler {
    pub handler_id: u32,
    pub plugin: Arc<WasmPlugin>,
}

pub trait ToFromWasmEvent {
    fn to_wasm_event(&self, state: &mut PluginHostState) -> crate::rocketmc::plugin::event::Event;

    fn from_wasm_event(
        event: crate::rocketmc::plugin::event::Event,
        state: &mut PluginHostState,
    ) -> Self;

    fn apply_wasm_event(
        &mut self,
        event: crate::rocketmc::plugin::event::Event,
        state: &mut PluginHostState,
    ) where
        Self: Sized,
    {
        *self = Self::from_wasm_event(event, state);
    }
}

pub(super) const fn to_wasm_position(position: Vector3<f64>) -> rocketmc::plugin::common::Position {
    (position.x, position.y, position.z)
}

pub(super) const fn from_wasm_position(
    position: rocketmc::plugin::common::Position,
) -> Vector3<f64> {
    Vector3::new(position.0, position.1, position.2)
}

pub(super) const fn to_wasm_block_position(
    position: BlockPos,
) -> rocketmc::plugin::common::BlockPos {
    rocketmc::plugin::common::BlockPos {
        x: position.0.x,
        y: position.0.y,
        z: position.0.z,
    }
}

pub(super) const fn from_wasm_block_position(
    position: rocketmc::plugin::common::BlockPos,
) -> BlockPos {
    BlockPos::new(position.x, position.y, position.z)
}

pub(super) fn to_wasm_block_name(block: &'static Block) -> String {
    format!("minecraft:{}", block.name)
}

pub(super) fn from_wasm_block_name(block_name: &str) -> &'static Block {
    Block::from_registry_key(block_name.strip_prefix("minecraft:").unwrap_or(block_name))
        .unwrap_or(&Block::AIR)
}

pub(super) fn to_wasm_entity_type(entity_type: &'static EntityType) -> String {
    format!("minecraft:{}", entity_type.resource_name)
}

pub(super) fn from_wasm_entity_type(entity_type: &str) -> &'static EntityType {
    EntityType::from_name(
        entity_type
            .strip_prefix("minecraft:")
            .unwrap_or(entity_type),
    )
    .unwrap_or(&EntityType::PLAYER)
}

pub(super) const fn to_wasm_hand(hand: Hand) -> rocketmc::plugin::common::Hand {
    match hand {
        Hand::Left => rocketmc::plugin::common::Hand::Left,
        Hand::Right => rocketmc::plugin::common::Hand::Right,
    }
}

pub(super) const fn from_wasm_hand(hand: rocketmc::plugin::common::Hand) -> Hand {
    match hand {
        rocketmc::plugin::common::Hand::Left => Hand::Left,
        rocketmc::plugin::common::Hand::Right => Hand::Right,
    }
}

pub(super) const fn to_wasm_entity_interaction_action(
    action: ActionType,
) -> rocketmc::plugin::event::EntityInteractionAction {
    match action {
        ActionType::Interact => rocketmc::plugin::event::EntityInteractionAction::Interact,
        ActionType::Attack => rocketmc::plugin::event::EntityInteractionAction::Attack,
        ActionType::InteractAt => rocketmc::plugin::event::EntityInteractionAction::InteractAt,
    }
}

pub(super) const fn from_wasm_entity_interaction_action(
    action: rocketmc::plugin::event::EntityInteractionAction,
) -> ActionType {
    match action {
        rocketmc::plugin::event::EntityInteractionAction::Interact => ActionType::Interact,
        rocketmc::plugin::event::EntityInteractionAction::Attack => ActionType::Attack,
        rocketmc::plugin::event::EntityInteractionAction::InteractAt => ActionType::InteractAt,
    }
}

pub(super) const fn to_wasm_game_mode(game_mode: GameMode) -> rocketmc::plugin::common::GameMode {
    match game_mode {
        GameMode::Survival => rocketmc::plugin::common::GameMode::Survival,
        GameMode::Creative => rocketmc::plugin::common::GameMode::Creative,
        GameMode::Adventure => rocketmc::plugin::common::GameMode::Adventure,
        GameMode::Spectator => rocketmc::plugin::common::GameMode::Spectator,
    }
}

pub(super) const fn from_wasm_game_mode(game_mode: rocketmc::plugin::common::GameMode) -> GameMode {
    match game_mode {
        rocketmc::plugin::common::GameMode::Survival => GameMode::Survival,
        rocketmc::plugin::common::GameMode::Creative => GameMode::Creative,
        rocketmc::plugin::common::GameMode::Adventure => GameMode::Adventure,
        rocketmc::plugin::common::GameMode::Spectator => GameMode::Spectator,
    }
}

pub(super) const fn to_wasm_click_type(click_type: ClickType) -> rocketmc::plugin::gui::ClickType {
    match click_type {
        ClickType::Left => rocketmc::plugin::gui::ClickType::Left,
        ClickType::Right => rocketmc::plugin::gui::ClickType::Right,
        ClickType::ShiftLeft => rocketmc::plugin::gui::ClickType::ShiftLeft,
        ClickType::ShiftRight => rocketmc::plugin::gui::ClickType::ShiftRight,
        ClickType::Middle => rocketmc::plugin::gui::ClickType::Middle,
        ClickType::Drop => rocketmc::plugin::gui::ClickType::Drop,
        ClickType::ControlDrop => rocketmc::plugin::gui::ClickType::ControlDrop,
        ClickType::DoubleClick => rocketmc::plugin::gui::ClickType::DoubleClick,
        ClickType::NumberKey(_) => rocketmc::plugin::gui::ClickType::NumberKey,
        ClickType::Unknown => rocketmc::plugin::gui::ClickType::Unknown,
    }
}

pub(super) const fn from_wasm_click_type(
    click_type: rocketmc::plugin::gui::ClickType,
) -> ClickType {
    match click_type {
        rocketmc::plugin::gui::ClickType::Left => ClickType::Left,
        rocketmc::plugin::gui::ClickType::Right => ClickType::Right,
        rocketmc::plugin::gui::ClickType::ShiftLeft => ClickType::ShiftLeft,
        rocketmc::plugin::gui::ClickType::ShiftRight => ClickType::ShiftRight,
        rocketmc::plugin::gui::ClickType::Middle => ClickType::Middle,
        rocketmc::plugin::gui::ClickType::Drop => ClickType::Drop,
        rocketmc::plugin::gui::ClickType::ControlDrop => ClickType::ControlDrop,
        rocketmc::plugin::gui::ClickType::DoubleClick => ClickType::DoubleClick,
        rocketmc::plugin::gui::ClickType::NumberKey => ClickType::NumberKey(0), // Default to 0
        rocketmc::plugin::gui::ClickType::Unknown => ClickType::Unknown,
    }
}

pub(super) fn consume_player(
    state: &mut PluginHostState,
    player: &Resource<rocketmc::plugin::player::Player>,
) -> Arc<Player> {
    state
        .resource_table
        .delete::<Arc<Player>>(Resource::new_own(player.rep()))
        .expect("invalid player resource handle")
}

pub(super) fn consume_text_component(
    state: &mut PluginHostState,
    text_component: &Resource<rocketmc::plugin::text::TextComponent>,
) -> rocketmc_util::text::TextComponent {
    state
        .resource_table
        .delete::<rocketmc_util::text::TextComponent>(Resource::new_own(text_component.rep()))
        .expect("invalid text-component resource handle")
}

pub(super) fn consume_world(
    state: &mut PluginHostState,
    world: &Resource<rocketmc::plugin::world::World>,
) -> Arc<World> {
    state
        .resource_table
        .delete::<Arc<World>>(Resource::new_own(world.rep()))
        .expect("invalid world resource handle")
}

type WasmEvent = crate::rocketmc::plugin::event::Event;

/// An event crossing into a guest handler and back, with its type erased.
trait PendingWasmEvent: Send {
    fn to_wasm(&self, state: &mut PluginHostState) -> WasmEvent;

    fn from_wasm(
        self: Box<Self>,
        returned_event: WasmEvent,
        state: &mut PluginHostState,
    ) -> Box<dyn Any + Send>;
}

struct NotifiedEvent<E>(E);

impl<E: ToFromWasmEvent + Send> PendingWasmEvent for NotifiedEvent<E> {
    fn to_wasm(&self, state: &mut PluginHostState) -> WasmEvent {
        self.0.to_wasm_event(state)
    }

    fn from_wasm(
        self: Box<Self>,
        returned_event: WasmEvent,
        state: &mut PluginHostState,
    ) -> Box<dyn Any + Send> {
        cleanup_event(&returned_event, state);
        Box::new(())
    }
}

struct BlockingEvent<E>(E);

impl<E: ToFromWasmEvent + Send + 'static> PendingWasmEvent for BlockingEvent<E> {
    fn to_wasm(&self, state: &mut PluginHostState) -> WasmEvent {
        self.0.to_wasm_event(state)
    }

    fn from_wasm(
        self: Box<Self>,
        returned_event: WasmEvent,
        state: &mut PluginHostState,
    ) -> Box<dyn Any + Send> {
        let mut updated_event = self.0;
        updated_event.apply_wasm_event(returned_event, state);
        Box::new(updated_event)
    }
}

impl WasmPluginEventHandler {
    // Kept non-generic over the event type so the guest round trip is compiled once, not
    // once per event (~27% of the rocketmc crate's LLVM IR before this was split out).
    async fn dispatch(
        &self,
        server: Arc<Server>,
        event: Box<dyn PendingWasmEvent>,
    ) -> wasmtime::Result<Box<dyn Any + Send>> {
        let handler_id = self.handler_id;
        let function = *self
            .plugin
            .instance::<crate::Plugin>()
            .func_handle_event()
            .func();
        self.plugin
            .store
            .call_guest(move |mut guest| {
                Box::pin(async move {
                    let (wasm_event, server_res) = guest.with(|mut store| {
                        let wasm_event = event.to_wasm(store.data_mut());
                        match store.data_mut().add(server) {
                            Ok(resource) => Ok((wasm_event, resource)),
                            Err(error) => {
                                cleanup_event(&wasm_event, store.data_mut());
                                Err(error)
                            }
                        }
                    })?;
                    // Lowering transfers these resources to the guest. Only a
                    // successfully returned event is owned by the host again.
                    let (returned_event,) = guest
                        .call_func::<(
                            u32,
                            Resource<crate::rocketmc::plugin::server::Server>,
                            WasmEvent,
                        ), (WasmEvent,)>(
                            function, (handler_id, server_res, wasm_event)
                        )
                        .await?;
                    Ok(guest.with(|mut store| event.from_wasm(returned_event, store.data_mut())))
                })
            })
            .await
    }
}

impl<E: Payload + ToFromWasmEvent + Clone + 'static> EventHandler<E> for WasmPluginEventHandler {
    fn handle<'a>(&'a self, server: &'a Arc<Server>, event: &'a E) -> BoxFuture<'a, ()> {
        Box::pin(async {
            let pending = Box::new(NotifiedEvent(event.clone()));
            if let Err(error) = self.dispatch(server.clone(), pending).await {
                tracing::error!(handler_id = self.handler_id, %error, "Wasm event handler failed");
            }
        })
    }

    fn handle_blocking<'a>(
        &'a self,
        server: &'a Arc<Server>,
        event: &'a mut E,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async {
            let pending = Box::new(BlockingEvent(event.clone()));
            match self.dispatch(server.clone(), pending).await {
                Ok(updated_event) => {
                    if let Ok(updated_event) = updated_event.downcast::<E>() {
                        *event = *updated_event;
                    }
                }
                Err(error) => {
                    tracing::error!(
                        handler_id = self.handler_id,
                        %error,
                        "Blocking Wasm event handler failed"
                    );
                }
            }
        })
    }
}
