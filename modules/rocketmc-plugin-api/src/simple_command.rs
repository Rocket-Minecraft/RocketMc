//! Spigot-style commands: `/name arg1 arg2 ...` handled by one closure that
//! receives the arguments as a list of strings, with optional tab completion.
//!
//! ```rust,ignore
//! use rocketmc_plugin_api::simple_command::SimpleCommand;
//!
//! SimpleCommand::new(["heal", "h"], "Heals a player")
//!     .permission("myplugin.heal")
//!     .executor(|sender, _server, args| {
//!         let who = args.get(0).unwrap_or("yourself");
//!         sender.send_message(&colorize(&format!("&aHealed {who}")));
//!         Ok(())
//!     })
//!     .completer(|_sender, server, _done, partial| {
//!         server.get_all_players().iter().map(|p| p.get_name()).collect()
//!     })
//!     .register(&context)?;
//! ```
//!
//! For typed arguments (players, positions, numbers) build a command with
//! [`Command`](crate::command::Command) and [`CommandNode`](crate::command::CommandNode) instead.

use crate::{
    Context, Result, Server,
    command::{ArgumentType, Command, CommandError, CommandNode, CommandSender, StringType},
    commands::{CommandHandler, CommandSuggestionHandler},
    text::TextComponent,
    wit::rocketmc::plugin::command::{
        Arg, CommandSuggestion, CommandSuggestions, ConsumedArgs, SuggestionRequest,
    },
};
use std::{str::FromStr, sync::Arc};

const ARGS_KEY: &str = "args";

/// The whitespace separated arguments of a command invocation (Bukkit's `String[] args`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandArgs {
    args: Vec<String>,
}

impl CommandArgs {
    /// Splits a raw argument string on whitespace.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        Self {
            args: raw.split_whitespace().map(str::to_string).collect(),
        }
    }

    /// Number of arguments.
    #[must_use]
    pub fn len(&self) -> usize {
        self.args.len()
    }

    /// Whether there are no arguments.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.args.is_empty()
    }

    /// The argument at `index`.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<&str> {
        self.args.get(index).map(String::as_str)
    }

    /// Parses the argument at `index` (e.g. `args.parse::<i32>(1)`).
    #[must_use]
    pub fn parse_at<T: FromStr>(&self, index: usize) -> Option<T> {
        self.get(index)?.parse().ok()
    }

    /// Joins arguments from `start` on with spaces (for messages / reasons).
    #[must_use]
    pub fn join_from(&self, start: usize) -> String {
        self.args
            .get(start..)
            .map(|s| s.join(" "))
            .unwrap_or_default()
    }

    /// Iterates over the arguments.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.args.iter().map(String::as_str)
    }

    /// All arguments as a slice.
    #[must_use]
    pub fn as_slice(&self) -> &[String] {
        &self.args
    }
}

type Executor = dyn Fn(&CommandSender, &Server, &CommandArgs) -> Result<(), String> + Send + Sync;
type Completer = dyn Fn(&CommandSender, &Server, &CommandArgs, &str) -> Vec<String> + Send + Sync;

struct ExecutorAdapter {
    run: Arc<Executor>,
    with_args: bool,
}

impl CommandHandler for ExecutorAdapter {
    fn handle(
        &self,
        sender: CommandSender,
        server: Server,
        args: ConsumedArgs,
    ) -> Result<i32, CommandError> {
        let parsed = if self.with_args {
            match args.get_value(ARGS_KEY) {
                Arg::Simple(raw) | Arg::Msg(raw) => CommandArgs::parse(&raw),
                _ => CommandArgs::default(),
            }
        } else {
            CommandArgs::default()
        };
        match (self.run)(&sender, &server, &parsed) {
            Ok(()) => Ok(1),
            Err(message) => Err(CommandError::CommandFailed(TextComponent::text(&message))),
        }
    }
}

struct CompleterAdapter {
    complete: Arc<Completer>,
}

/// Splits the argument text into the already completed arguments and the partial last one.
/// Returns `(completed, partial, byte_offset_of_partial_within_text)`.
pub(crate) fn split_partial(text: &str) -> (CommandArgs, &str, usize) {
    let offset = text.rfind(char::is_whitespace).map_or(0, |i| i + 1);
    (CommandArgs::parse(&text[..offset]), &text[offset..], offset)
}

impl CommandSuggestionHandler for CompleterAdapter {
    fn suggest(
        &self,
        sender: CommandSender,
        server: Server,
        request: SuggestionRequest,
    ) -> CommandSuggestions {
        let start = (request.start as usize).min(request.input.len());
        let text = request.input.get(start..).unwrap_or("");
        let (done, partial, offset) = split_partial(text);
        let lowered = partial.to_lowercase();
        let values = (self.complete)(&sender, &server, &done, partial)
            .into_iter()
            .filter(|candidate| candidate.to_lowercase().starts_with(&lowered))
            .map(|value| CommandSuggestion {
                value,
                tooltip: None,
            })
            .collect();
        let token_start = start + offset;
        CommandSuggestions {
            start: u32::try_from(token_start).unwrap_or(u32::MAX),
            length: u32::try_from(request.input.len().saturating_sub(token_start)).unwrap_or(0),
            values,
        }
    }
}

/// Builder for a Spigot-style command.
pub struct SimpleCommand {
    names: Vec<String>,
    description: String,
    permission: String,
    executor: Option<Arc<Executor>>,
    completer: Option<Arc<Completer>>,
}

impl SimpleCommand {
    /// Starts a command. The first name is the primary name, the rest are aliases.
    pub fn new<I, S>(names: I, description: impl Into<String>) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            names: names.into_iter().map(Into::into).collect(),
            description: description.into(),
            permission: String::new(),
            executor: None,
            completer: None,
        }
    }

    /// Permission node required to run the command (empty = everyone).
    #[must_use]
    pub fn permission(mut self, node: impl Into<String>) -> Self {
        self.permission = node.into();
        self
    }

    /// The command logic. Return `Err(message)` to show a red failure message to the sender.
    #[must_use]
    pub fn executor<F>(mut self, f: F) -> Self
    where
        F: Fn(&CommandSender, &Server, &CommandArgs) -> Result<(), String> + Send + Sync + 'static,
    {
        self.executor = Some(Arc::new(f));
        self
    }

    /// Tab completion: receives the completed arguments and the partial last one and returns
    /// candidates; they are filtered by the partial text automatically.
    #[must_use]
    pub fn completer<F>(mut self, f: F) -> Self
    where
        F: Fn(&CommandSender, &Server, &CommandArgs, &str) -> Vec<String> + Send + Sync + 'static,
    {
        self.completer = Some(Arc::new(f));
        self
    }

    /// Registers the command with the server.
    ///
    /// # Errors
    /// Fails if no executor was set or no name was given.
    pub fn register(self, context: &Context) -> Result<()> {
        if self.names.is_empty() {
            return Err("SimpleCommand needs at least one name".to_string());
        }
        let run = self
            .executor
            .ok_or_else(|| "SimpleCommand needs an executor".to_string())?;

        let mut args_node =
            CommandNode::argument(ARGS_KEY, &ArgumentType::String(StringType::Greedy)).execute(
                ExecutorAdapter {
                    run: Arc::clone(&run),
                    with_args: true,
                },
            );
        if let Some(complete) = self.completer {
            args_node = args_node.suggest(CompleterAdapter { complete });
        }

        let command = Command::new(&self.names, &self.description)
            .execute(ExecutorAdapter {
                run,
                with_args: false,
            })
            .then(args_node);
        context.register_command(command, &self.permission);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_helpers() {
        let args = CommandArgs::parse("  give  Steve 5 diamond sword ");
        assert_eq!(args.len(), 5);
        assert_eq!(args.get(1), Some("Steve"));
        assert_eq!(args.parse_at::<i32>(2), Some(5));
        assert_eq!(args.parse_at::<i32>(1), None);
        assert_eq!(args.join_from(3), "diamond sword");
        assert_eq!(args.join_from(9), "");
        assert!(CommandArgs::parse("   ").is_empty());
    }

    #[test]
    fn partial_splitting() {
        let (done, partial, offset) = split_partial("give St");
        assert_eq!(done.as_slice(), ["give"]);
        assert_eq!(partial, "St");
        assert_eq!(offset, 5);

        let (done, partial, offset) = split_partial("gi");
        assert!(done.is_empty());
        assert_eq!(partial, "gi");
        assert_eq!(offset, 0);

        let (done, partial, offset) = split_partial("give ");
        assert_eq!(done.as_slice(), ["give"]);
        assert_eq!(partial, "");
        assert_eq!(offset, 5);
    }
}
