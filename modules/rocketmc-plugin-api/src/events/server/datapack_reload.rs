use crate::wit::rocketmc::plugin::event::{DatapackReloadEventData, Event, EventType};

use super::super::FromIntoEvent;

/// Event triggered after the server's datapacks were reloaded. Not cancellable.
pub struct DatapackReloadEvent;
impl FromIntoEvent for DatapackReloadEvent {
    const EVENT_TYPE: EventType = EventType::DatapackReloadEvent;
    type Data = DatapackReloadEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::DatapackReloadEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::DatapackReloadEvent(data)
    }
}
