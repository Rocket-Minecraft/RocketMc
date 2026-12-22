use crate::command::context::command_context::CommandContext;
use crate::command::context::command_source::CommandSource;

pub use rocketmc_command::node::*;

pub mod attached {
    pub use rocketmc_command::node::attached::*;
    pub type AttachedNode =
        rocketmc_command::node::attached::AttachedNode<crate::command::CommandSource>;
    pub type RootAttachedNode =
        rocketmc_command::node::attached::RootAttachedNode<crate::command::CommandSource>;
    pub type LiteralAttachedNode =
        rocketmc_command::node::attached::LiteralAttachedNode<crate::command::CommandSource>;
    pub type CommandAttachedNode =
        rocketmc_command::node::attached::CommandAttachedNode<crate::command::CommandSource>;
    pub type ArgumentAttachedNode =
        rocketmc_command::node::attached::ArgumentAttachedNode<crate::command::CommandSource>;
}

pub mod detached {
    pub use rocketmc_command::node::detached::*;
    pub type DetachedNode =
        rocketmc_command::node::detached::DetachedNode<crate::command::CommandSource>;
    pub type LiteralDetachedNode =
        rocketmc_command::node::detached::LiteralDetachedNode<crate::command::CommandSource>;
    pub type CommandDetachedNode =
        rocketmc_command::node::detached::CommandDetachedNode<crate::command::CommandSource>;
    pub type ArgumentDetachedNode =
        rocketmc_command::node::detached::ArgumentDetachedNode<crate::command::CommandSource>;
}

pub mod tree {
    pub use rocketmc_command::node::tree::*;
    pub type Tree = rocketmc_command::node::tree::Tree<crate::command::CommandSource>;
}

pub mod dispatcher {
    pub use rocketmc_command::dispatcher::*;
    pub type CommandDispatcher =
        rocketmc_command::dispatcher::CommandDispatcher<crate::command::CommandSource>;
}

pub type Command = rocketmc_command::node::Command<CommandSource>;
pub type Requirement = rocketmc_command::node::Requirement<CommandSource>;
pub type Requirements = rocketmc_command::node::Requirements<CommandSource>;
pub type RedirectModifier = rocketmc_command::node::RedirectModifier<CommandSource>;
pub type RedirectModifierResult = rocketmc_command::node::RedirectModifierResult<CommandSource>;
pub type RedirectModifierExecutor = rocketmc_command::node::RedirectModifierExecutor<CommandSource>;

/// A struct implementing this trait is able to run with a given context.
pub trait CommandExecutor: Sync + Send {
    /// Executes this executor for a command.
    fn execute(&self, context: &CommandContext) -> rocketmc_command::node::CommandExecutorResult;
}

pub struct CommandExecutorAdapter<T>(pub T);

impl<T: CommandExecutor> rocketmc_command::node::CommandExecutor<CommandSource>
    for CommandExecutorAdapter<T>
{
    fn execute(
        &self,
        context: &rocketmc_command::context::command_context::CommandContext<'_, CommandSource>,
    ) -> rocketmc_command::node::CommandExecutorResult {
        self.0.execute(context)
    }
}

pub struct ArcCommandExecutorAdapter(pub std::sync::Arc<dyn CommandExecutor>);

impl rocketmc_command::node::CommandExecutor<CommandSource> for ArcCommandExecutorAdapter {
    fn execute(
        &self,
        context: &rocketmc_command::context::command_context::CommandContext<'_, CommandSource>,
    ) -> rocketmc_command::node::CommandExecutorResult {
        self.0.execute(context)
    }
}
