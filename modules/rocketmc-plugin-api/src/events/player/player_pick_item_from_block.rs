use crate::wit::rocketmc::plugin::event::{Event, EventType, PlayerPickItemFromBlockEventData};

use super::super::FromIntoEvent;

/// An event that occurs when a player middle-clicks a block to pick it. Cancelling ignores the pick.
pub struct PlayerPickItemFromBlockEvent;
impl FromIntoEvent for PlayerPickItemFromBlockEvent {
    const EVENT_TYPE: EventType = EventType::PlayerPickItemFromBlockEvent;
    type Data = PlayerPickItemFromBlockEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::PlayerPickItemFromBlockEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::PlayerPickItemFromBlockEvent(data)
    }
}
