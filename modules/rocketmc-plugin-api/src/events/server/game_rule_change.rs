use super::super::FromIntoEvent;
use crate::wit::rocketmc::plugin::event::{Event, EventType, GameRuleChangeEventData};

/// Event triggered before a game rule changes.
///
/// Game rules are shared by every world, so there is one event per change,
/// whether it came from a command, a player, the management protocol or a
/// plugin. A handler may edit `new_value` as long as it keeps the rule's kind
/// (integer or boolean). Cancelling leaves the rule as it is.
pub struct GameRuleChangeEvent;
impl FromIntoEvent for GameRuleChangeEvent {
    const EVENT_TYPE: EventType = EventType::GameRuleChangeEvent;
    type Data = GameRuleChangeEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::GameRuleChangeEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::GameRuleChangeEvent(data)
    }
}
