use crate::wit::rocketmc::plugin::event::{Event, EventType, PlayerTrackEntityEventData};

use super::super::FromIntoEvent;

/// Event triggered before an entity becomes visible to a player. Cancellable.
pub struct PlayerTrackEntityEvent;
impl FromIntoEvent for PlayerTrackEntityEvent {
    const EVENT_TYPE: EventType = EventType::PlayerTrackEntityEvent;
    type Data = PlayerTrackEntityEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::PlayerTrackEntityEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::PlayerTrackEntityEvent(data)
    }
}
