use crate::command::argument_builder::{ArgumentBuilder, argument, command, literal};
use crate::command::argument_types::dialog::{DialogArg, DialogArgumentType};
use crate::command::argument_types::entity::EntityArgumentType;
use crate::command::context::command_context::CommandContext;
use crate::command::errors::error_types::LiteralCommandErrorType;
use crate::command::node::dispatcher::CommandDispatcher;
use crate::command::node::{CommandExecutor, CommandExecutorResult};
use rocketmc_protocol::IdOr;
use rocketmc_protocol::java::client::dialog::DialogNBT;
use rocketmc_protocol::java::client::play::{CPlayClearDialog, CPlayShowDialog};
use rocketmc_util::PermissionLvl;
use rocketmc_util::permission::{Permission, PermissionDefault, PermissionRegistry};
use rocketmc_util::text::TextComponent;

const DESCRIPTION: &str = "Manages player dialog screens.";
const PERMISSION: &str = "minecraft:command.dialog";

const ARG_TARGETS: &str = "targets";
const ARG_DIALOG: &str = "dialog";

/// Shows an inline dialog to a player, firing `DialogShowEvent` first.
///
/// Returns `false` when a plugin cancelled it. The typed `Dialog` on the event is a read-only
/// view of the compound: plugins can observe and cancel, but edits do not change what is sent.
pub fn show_dialog_to_player(
    player: &std::sync::Arc<crate::entity::player::Player>,
    compound: &rocketmc_nbt::compound::NbtCompound,
) -> bool {
    if let Some(server) = player.world().server.upgrade() {
        let mut event = crate::plugin::api::events::dialog::dialog_show::DialogShowEvent::new(
            player.clone(),
            rocketmc_protocol::java::client::dialog::Dialog::from_nbt(compound),
        );
        server.plugin_manager.fire_blocking(&server, &mut event);
        if event.cancelled {
            return false;
        }
    }
    let packet = CPlayShowDialog::new(IdOr::Value(DialogNBT::from_nbt(compound)));
    player.try_send_client_packet(&packet);
    true
}

/// Clears the open dialog of a player, firing `DialogClearEvent` first.
///
/// Returns `false` when a plugin cancelled it.
pub fn clear_dialog_for_player(player: &std::sync::Arc<crate::entity::player::Player>) -> bool {
    if let Some(server) = player.world().server.upgrade() {
        let mut event =
            crate::plugin::api::events::dialog::dialog_clear::DialogClearEvent::new(player.clone());
        server.plugin_manager.fire_blocking(&server, &mut event);
        if event.cancelled {
            return false;
        }
    }
    player.try_send_client_packet(&CPlayClearDialog::new());
    true
}

struct DialogClearExecutor;

impl CommandExecutor for DialogClearExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let targets = EntityArgumentType::get_players(context, ARG_TARGETS)?;

        let targets: Vec<_> = targets
            .into_iter()
            .filter(clear_dialog_for_player)
            .collect();
        let count = targets.len();

        let msg = if count == 1 {
            TextComponent::text(format!(
                "Cleared dialog for {}",
                targets[0].gameprofile.name
            ))
        } else {
            TextComponent::text(format!("Cleared dialogs for {count} players"))
        };
        context.source.send_feedback(msg, true);

        Ok(count as i32)
    }
}

static REGISTRY_ERROR: LiteralCommandErrorType = LiteralCommandErrorType::new(
    "Registry-defined dialogs are not yet supported. Please specify the dialog inline using SNBT.",
);

struct DialogShowExecutor;

impl CommandExecutor for DialogShowExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let targets = EntityArgumentType::get_players(context, ARG_TARGETS)?;
        let dialog_arg = DialogArgumentType::get(context, ARG_DIALOG)?;

        match dialog_arg {
            DialogArg::Nbt(compound) => {
                let targets: Vec<_> = targets
                    .into_iter()
                    .filter(|player| show_dialog_to_player(player, compound))
                    .collect();
                let count = targets.len();

                let msg = if count == 1 {
                    TextComponent::text(format!("Showed dialog to {}", targets[0].gameprofile.name))
                } else {
                    TextComponent::text(format!("Showed dialog to {count} players"))
                };
                context.source.send_feedback(msg, true);

                Ok(count as i32)
            }
            DialogArg::Id(_id) => Err(REGISTRY_ERROR.create_without_context()),
        }
    }
}

pub fn register(dispatcher: &mut CommandDispatcher, registry: &PermissionRegistry) {
    registry.register_permission_or_panic(Permission::new(
        PERMISSION,
        DESCRIPTION,
        PermissionDefault::Op(PermissionLvl::Two),
    ));

    dispatcher.register(
        command("dialog", DESCRIPTION)
            .requires(PERMISSION)
            .then(literal("clear").then(
                argument(ARG_TARGETS, EntityArgumentType::Players).executes(DialogClearExecutor),
            ))
            .then(
                literal("show").then(
                    argument(ARG_TARGETS, EntityArgumentType::Players).then(
                        argument(ARG_DIALOG, DialogArgumentType).executes(DialogShowExecutor),
                    ),
                ),
            ),
    );
}
