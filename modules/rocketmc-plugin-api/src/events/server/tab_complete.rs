use crate::wit::rocketmc::plugin::event::{Event, EventType, TabCompleteEventData};

use super::super::FromIntoEvent;

/// Event triggered when a client asks for command suggestions; edit `completions` or cancel. Cancellable.
pub struct TabCompleteEvent;
impl FromIntoEvent for TabCompleteEvent {
    const EVENT_TYPE: EventType = EventType::TabCompleteEvent;
    type Data = TabCompleteEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::TabCompleteEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::TabCompleteEvent(data)
    }
}
