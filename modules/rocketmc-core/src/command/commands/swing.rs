use std::sync::Arc;

use crate::command::argument_builder::{
    ArgumentBuilder, LiteralArgumentBuilder, argument, command, literal,
};
use crate::command::argument_types::entity::EntityArgumentType;
use crate::command::argument_types::time::TimeArgumentType;
use crate::command::context::command_context::CommandContext;
use crate::command::context::command_source::CommandSource;
use crate::command::errors::error_types::CommandErrorType;
use crate::command::node::dispatcher::CommandDispatcher;
use crate::command::node::{CommandExecutor, CommandExecutorResult};
use crate::entity::EntityBase;
use rocketmc_data::translation;
use rocketmc_protocol::java::client::play::{DEFAULT_SWING_DURATION, SwingAnimationType};
use rocketmc_util::PermissionLvl;
use rocketmc_util::permission::{Permission, PermissionDefault, PermissionRegistry};
use rocketmc_util::text::TextComponent;

const DESCRIPTION: &str = "Causes entities to swing their arm.";

const PERMISSION: &str = "minecraft:command.swing";

const ARG_TARGETS: &str = "targets";
const ARG_DURATION: &str = "duration";

const ERROR_NO_LIVING_ENTITY: CommandErrorType<0> = CommandErrorType::new(
    translation::java::COMMANDS_SWING_FAILED_NOTLIVING,
    translation::java::COMMANDS_SWING_FAILED_NOTLIVING,
);

#[derive(Clone, Copy)]
enum HandType {
    MainHand,
    OffHand,
}

#[derive(Clone, Copy)]
enum AnimationTypeArg {
    Whack,
    Stab,
    None,
}

impl AnimationTypeArg {
    const fn to_wire(self) -> SwingAnimationType {
        match self {
            Self::Whack => SwingAnimationType::Whack,
            Self::Stab => SwingAnimationType::Stab,
            Self::None => SwingAnimationType::None,
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn perform_swing(
    source: &CommandSource,
    targets: &[Arc<dyn EntityBase>],
    hand: HandType,
    animation: AnimationTypeArg,
    duration: i32,
) -> CommandExecutorResult {
    let mut living_count = 0;
    let mut first_living = None;
    let wire_animation = animation.to_wire();

    for target in targets {
        if let Some(living) = target.get_living_entity() {
            match hand {
                HandType::MainHand => living.swing_hand_with(wire_animation, duration),
                HandType::OffHand => living.swing_off_hand_with(wire_animation, duration),
            }
            if first_living.is_none() {
                first_living = Some(target);
            }
            living_count += 1;
        }
    }

    if living_count == 0 {
        return Err(ERROR_NO_LIVING_ENTITY.create_without_context());
    }

    let msg = if living_count == 1 {
        let target = first_living.unwrap_or(&targets[0]);
        TextComponent::translate_cross(
            translation::java::COMMANDS_SWING_SUCCESS_SINGLE,
            translation::java::COMMANDS_SWING_SUCCESS_SINGLE,
            [target.get_display_name()],
        )
    } else {
        TextComponent::translate_cross(
            translation::java::COMMANDS_SWING_SUCCESS_MULTIPLE,
            translation::java::COMMANDS_SWING_SUCCESS_MULTIPLE,
            [TextComponent::text(living_count.to_string())],
        )
    };

    source.send_feedback(msg, true);

    Ok(living_count)
}

struct TargetsExecutor {
    hand: HandType,
    animation: AnimationTypeArg,
    duration: i32,
}

impl CommandExecutor for TargetsExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let targets = EntityArgumentType::get_entities(context, ARG_TARGETS)?;
        perform_swing(
            context.source.as_ref(),
            &targets,
            self.hand,
            self.animation,
            self.duration,
        )
    }
}

struct AnimationExecutor {
    hand: HandType,
    animation: AnimationTypeArg,
}

impl CommandExecutor for AnimationExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let targets = EntityArgumentType::get_entities(context, ARG_TARGETS)?;
        let duration = TimeArgumentType::get(context, ARG_DURATION)?;
        perform_swing(
            context.source.as_ref(),
            &targets,
            self.hand,
            self.animation,
            duration,
        )
    }
}

struct SelfExecutor;

impl CommandExecutor for SelfExecutor {
    fn execute(&self, context: &CommandContext) -> CommandExecutorResult {
        let target = context.source.entity_or_err()?;
        perform_swing(
            context.source.as_ref(),
            &[target],
            HandType::MainHand,
            AnimationTypeArg::Whack,
            DEFAULT_SWING_DURATION,
        )
    }
}

/// Builds one `whack`/`stab`/`none` literal with the optional vanilla 26.3
/// duration argument.
fn animation_literal(
    hand: HandType,
    name: &'static str,
    animation: AnimationTypeArg,
) -> LiteralArgumentBuilder {
    literal(name)
        .executes(TargetsExecutor {
            hand,
            animation,
            duration: DEFAULT_SWING_DURATION,
        })
        .then(
            argument(ARG_DURATION, TimeArgumentType::new(1))
                .executes(AnimationExecutor { hand, animation }),
        )
}

/// Builds the `mainhand`/`offhand` literal with the vanilla 26.3
/// `swing_animation` and duration arguments below it.
fn hand_literal(hand: HandType) -> LiteralArgumentBuilder {
    let name = match hand {
        HandType::MainHand => "mainhand",
        HandType::OffHand => "offhand",
    };
    literal(name)
        .executes(TargetsExecutor {
            hand,
            animation: AnimationTypeArg::Whack,
            duration: DEFAULT_SWING_DURATION,
        })
        .then(animation_literal(hand, "whack", AnimationTypeArg::Whack))
        .then(animation_literal(hand, "stab", AnimationTypeArg::Stab))
        .then(animation_literal(hand, "none", AnimationTypeArg::None))
}

pub fn register(dispatcher: &mut CommandDispatcher, registry: &PermissionRegistry) {
    registry.register_permission_or_panic(Permission::new(
        PERMISSION,
        DESCRIPTION,
        PermissionDefault::Op(PermissionLvl::Two),
    ));

    dispatcher.register(
        command("swing", DESCRIPTION)
            .requires(PERMISSION)
            .then(
                argument(ARG_TARGETS, EntityArgumentType::Entities)
                    .executes(TargetsExecutor {
                        hand: HandType::MainHand,
                        animation: AnimationTypeArg::Whack,
                        duration: DEFAULT_SWING_DURATION,
                    })
                    .then(hand_literal(HandType::MainHand))
                    .then(hand_literal(HandType::OffHand)),
            )
            .executes(SelfExecutor),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn parse_swing() {
        let mut dispatcher = CommandDispatcher::new();
        let registry = PermissionRegistry::default();
        register(&mut dispatcher, &registry);

        let source = Arc::new(CommandSource::dummy());

        let result = dispatcher.parse_input("swing", &source);
        assert!(result.errors.is_empty());

        let result = dispatcher.parse_input("swing @e", &source);
        assert!(result.errors.is_empty());

        let result = dispatcher.parse_input("swing @e mainhand", &source);
        assert!(result.errors.is_empty());

        let result = dispatcher.parse_input("swing @e offhand", &source);
        assert!(result.errors.is_empty());

        let result = dispatcher.parse_input("swing @e mainhand whack", &source);
        assert!(result.errors.is_empty());

        let result = dispatcher.parse_input("swing @e mainhand stab", &source);
        assert!(result.errors.is_empty());

        let result = dispatcher.parse_input("swing @e offhand none", &source);
        assert!(result.errors.is_empty());

        let result = dispatcher.parse_input("swing @e mainhand stab 20", &source);
        assert!(result.errors.is_empty());

        let result = dispatcher.parse_input("swing @e offhand none 1s", &source);
        assert!(result.errors.is_empty());
    }
}
