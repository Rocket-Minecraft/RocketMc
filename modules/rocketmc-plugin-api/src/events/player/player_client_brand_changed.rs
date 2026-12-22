use crate::wit::rocketmc::plugin::event::{Event, EventType, PlayerClientBrandChangedEventData};

use super::super::FromIntoEvent;

/// Event triggered when a playing client sends a different brand. Not cancellable.
pub struct PlayerClientBrandChangedEvent;
impl FromIntoEvent for PlayerClientBrandChangedEvent {
    const EVENT_TYPE: EventType = EventType::PlayerClientBrandChangedEvent;
    type Data = PlayerClientBrandChangedEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::PlayerClientBrandChangedEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::PlayerClientBrandChangedEvent(data)
    }
}
