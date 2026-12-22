use rocketmc_data::game_rules::{GameRule, GameRuleValue};
use rocketmc_macros::{Event, cancellable};

/// The value of a game rule in a [`GameRuleChangeEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameRuleChangeValue {
    /// An integer game rule.
    Int(i64),
    /// A boolean game rule.
    Bool(bool),
}

impl GameRuleChangeValue {
    /// Returns whether both values are the same kind (both integer or both boolean).
    #[must_use]
    pub const fn is_same_kind(self, other: Self) -> bool {
        matches!(
            (self, other),
            (Self::Int(_), Self::Int(_)) | (Self::Bool(_), Self::Bool(_))
        )
    }
}

impl From<GameRuleValue<i64, bool>> for GameRuleChangeValue {
    fn from(value: GameRuleValue<i64, bool>) -> Self {
        match value {
            GameRuleValue::Int(v) => Self::Int(v),
            GameRuleValue::Bool(v) => Self::Bool(v),
        }
    }
}

impl From<GameRuleValue<&i64, &bool>> for GameRuleChangeValue {
    fn from(value: GameRuleValue<&i64, &bool>) -> Self {
        match value {
            GameRuleValue::Int(v) => Self::Int(*v),
            GameRuleValue::Bool(v) => Self::Bool(*v),
        }
    }
}

/// Where a game rule change came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameRuleChangeSource {
    /// The `/gamerule` command.
    Command,
    /// A player through the game rule screen in the client.
    Player,
    /// The management protocol.
    Management,
    /// A plugin.
    Plugin,
}

/// An event that occurs when a game rule is about to change.
///
/// Game rules are shared by every world on the server, so the event is fired
/// once per change. A handler may edit `new_value` and the edited value is
/// applied. If its kind no longer matches the rule (integer vs boolean), the
/// change is dropped. Cancelling the event leaves the rule as it is.
#[cancellable]
#[derive(Event, Clone)]
pub struct GameRuleChangeEvent {
    /// The game rule that changes.
    pub rule: GameRule,

    /// The value before the change.
    pub old_value: GameRuleChangeValue,

    /// The value the rule is about to get.
    pub new_value: GameRuleChangeValue,

    /// Where the change came from.
    pub source: GameRuleChangeSource,
}
