use super::super::FromIntoEvent;
use crate::wit::rocketmc::plugin::event::{Event, EventType, WorldBorderChangeEventData};

/// Event triggered before a world border changes.
///
/// The data says which part of the border changes and holds the settings
/// before and after. Only the settings that belong to the change type are
/// applied from `new_settings` (plus `lerp_millis` for a size change), so a
/// handler can adjust them. Cancelling leaves the border as it is.
pub struct WorldBorderChangeEvent;
impl FromIntoEvent for WorldBorderChangeEvent {
    const EVENT_TYPE: EventType = EventType::WorldBorderChangeEvent;
    type Data = WorldBorderChangeEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::WorldBorderChangeEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::WorldBorderChangeEvent(data)
    }
}
