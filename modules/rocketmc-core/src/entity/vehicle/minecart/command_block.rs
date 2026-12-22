use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};

use rocketmc_data::item_stack::ItemStack;
use rocketmc_nbt::compound::NbtCompound;

use crate::block::entities::BlockEntity;
use crate::block::entities::command_block::CommandBlockEntity;
use crate::command::CommandSender;
use crate::entity::{Entity, player::Player};
use crate::server::Server;

/// Vanilla `MinecartCommandBlock` (26.3): a command block riding inside a
/// minecart. The cart stores the `BaseCommandBlock` state (command, last
/// output, success count, track-output, custom name) itself and runs it when
/// it rolls over a **powered activator rail** (with the 4-tick
/// `ACTIVATION_DELAY` cooldown); the detector-rail comparator reads the last
/// run's success count.
///
/// The dispatch is routed through the existing block command path by building
/// a transient `CommandBlockEntity` at the cart's current position — the same
/// rebuild pattern the block-side `set_command_block` packet handler uses —
/// so `~` coordinates resolve at the cart like vanilla's
/// `MinecartCommandBase.createCommandSourceStack`.
pub(super) struct CommandBlockMinecart {
    command: StdMutex<String>,
    last_output: StdMutex<String>,
    success_count: AtomicU32,
    track_output: AtomicBool,
    /// Vanilla `CommandBlockLogic.customName`.
    custom_name: StdMutex<Option<rocketmc_util::text::TextComponent>>,
    last_activated: AtomicI32,
}

impl CommandBlockMinecart {
    /// Vanilla `MinecartCommandBlock.ACTIVATION_DELAY`.
    const ACTIVATION_DELAY: i32 = 4;

    pub(super) const fn new() -> Self {
        Self {
            command: StdMutex::new(String::new()),
            last_output: StdMutex::new(String::new()),
            success_count: AtomicU32::new(0),
            track_output: AtomicBool::new(true),
            custom_name: StdMutex::new(None),
            last_activated: AtomicI32::new(0),
        }
    }

    /// The command currently stored on the cart.
    pub(super) fn command(&self) -> String {
        self.command
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Vanilla `MinecartCommandBlock.activateMinecart(level, x, y, z, state)`:
    /// `if (state && tickCount - lastActivated >= 4) { performCommand; lastActivated = tickCount; }`.
    pub(super) fn activate(&self, entity: &Entity, powered: bool, server: &Arc<Server>) {
        if !powered {
            return;
        }

        let tick_count = entity.tick_count.load(Ordering::Relaxed);
        let last_activated = self.last_activated.load(Ordering::Relaxed);
        if tick_count - last_activated < Self::ACTIVATION_DELAY {
            return;
        }

        self.perform_command(entity, server);
        self.last_activated.store(tick_count, Ordering::Relaxed);
    }

    /// Vanilla `BaseCommandBlock.performCommand(level)`: the game-rule gate
    /// (`commandBlocksWork`), success count reset, dispatch with the cart as
    /// the source position, then the success count / last output are read
    /// back into the cart's own state.
    fn perform_command(&self, entity: &Entity, server: &Arc<Server>) {
        let world = entity.world.load();
        if !world.level_info.load().game_rules.command_blocks_work {
            return;
        }

        let command = self.command();
        if command.is_empty() {
            self.success_count.store(0, Ordering::Release);
            return;
        }

        // A transient command block entity at the cart's current position:
        // the dispatch writes last output / success count into it, exactly
        // like the block-side editor handler rebuilds the entity.
        let transient = CommandBlockEntity {
            position: entity.block_pos.load(),
            powered: AtomicBool::new(false),
            condition_met: AtomicBool::new(false),
            auto: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            command: StdMutex::new(command),
            last_output: StdMutex::new(self.last_output()),
            track_output: AtomicBool::new(self.track_output.load(Ordering::Relaxed)),
            success_count: AtomicU32::new(0),
            custom_name: StdMutex::new(
                self.custom_name
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone(),
            ),
        };

        let transient_arc = Arc::new(transient);
        let source = CommandSender::CommandBlock(Arc::clone(&transient_arc), world.clone())
            .into_source(server);
        let command = self.command();
        server
            .command_dispatcher
            .load()
            .handle_command(&source, &command);

        // Read the dispatch results back into the cart's own state.
        self.success_count.store(
            transient_arc.success_count.load(Ordering::Relaxed),
            Ordering::Release,
        );
        *self
            .last_output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = transient_arc
            .last_output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
    }

    fn last_output(&self) -> String {
        self.last_output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Vanilla detector-rail comparator output for a command-block minecart:
    /// the success count of the last performed command.
    pub(super) fn success_count(&self) -> u32 {
        self.success_count.load(Ordering::Relaxed)
    }

    /// Vanilla `MinecartCommandBlock.interact` opens the cart's command
    /// editor. The editor screen is not implemented; consuming the
    /// interaction would leave the cart unusable (and the cart is never
    /// ridden — vanilla does not board players into command carts), so let
    /// the interaction pass through instead.
    pub(super) const fn interact(&self, _player: &Player, _item_stack: &mut ItemStack) -> bool {
        false
    }

    pub(super) fn init_data_tracker(&self, entity: &Entity) {
        let command = self.command();
        entity.set_synced_data(
            rocketmc_data::tracked_data::command_block_minecart::ID_COMMAND_NAME,
            command,
        );
    }

    /// Vanilla `MinecartCommandBlock.readAdditionalSaveData` →
    /// `BaseCommandBlock.load`, then syncs the tracked command field.
    pub(super) fn read_nbt(&self, entity: &Entity, nbt: &NbtCompound) {
        let loaded = CommandBlockEntity::from_nbt(nbt, entity.block_pos.load());

        *self
            .command
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            loaded.command.into_inner().unwrap_or_default();
        *self
            .last_output
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            loaded.last_output.into_inner().unwrap_or_default();
        self.track_output.store(
            loaded.track_output.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        self.success_count.store(
            loaded.success_count.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        *self
            .custom_name
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            loaded.custom_name.into_inner().unwrap_or_default();

        let command = self.command();
        entity.set_synced_data(
            rocketmc_data::tracked_data::command_block_minecart::ID_COMMAND_NAME,
            command,
        );
    }

    /// Vanilla `MinecartCommandBlock.addAdditionalSaveData` →
    /// `BaseCommandBlock.save`. A transient entity is rebuilt from the cart's
    /// state so the existing writer (`Command`, `SuccessCount`, `LastOutput`,
    /// `TrackOutput`, `CustomName`) is reused verbatim.
    pub(super) fn write_nbt(&self, nbt: &mut NbtCompound) {
        let transient = CommandBlockEntity {
            position: rocketmc_util::math::position::BlockPos::ZERO,
            powered: AtomicBool::new(false),
            condition_met: AtomicBool::new(false),
            auto: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            command: StdMutex::new(self.command()),
            last_output: StdMutex::new(self.last_output()),
            track_output: AtomicBool::new(self.track_output.load(Ordering::Relaxed)),
            success_count: AtomicU32::new(self.success_count.load(Ordering::Relaxed)),
            custom_name: StdMutex::new(
                self.custom_name
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone(),
            ),
        };
        BlockEntity::write_nbt(&transient, nbt);
    }
}
