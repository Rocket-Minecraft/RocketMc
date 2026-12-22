use crate::wit::rocketmc::plugin::event::{
    Event, EventType, PlayerStonecutterRecipeSelectEventData,
};

use super::super::FromIntoEvent;

/// Event triggered when a player selects an option in this crafting block. Cancellable.
pub struct PlayerStonecutterRecipeSelectEvent;
impl FromIntoEvent for PlayerStonecutterRecipeSelectEvent {
    const EVENT_TYPE: EventType = EventType::PlayerStonecutterRecipeSelectEvent;
    type Data = PlayerStonecutterRecipeSelectEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::PlayerStonecutterRecipeSelectEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::PlayerStonecutterRecipeSelectEvent(data)
    }
}
