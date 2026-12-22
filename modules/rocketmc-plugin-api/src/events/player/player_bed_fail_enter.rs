use crate::wit::rocketmc::plugin::event::{Event, EventType, PlayerBedFailEnterEventData};

use super::super::FromIntoEvent;

/// An event that occurs when a player fails to enter a bed. `reason` is one of `not_possible_now`, `obstructed`, `too_far_away`, `not_safe` or `other_problem`.
pub struct PlayerBedFailEnterEvent;
impl FromIntoEvent for PlayerBedFailEnterEvent {
    const EVENT_TYPE: EventType = EventType::PlayerBedFailEnterEvent;
    type Data = PlayerBedFailEnterEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::PlayerBedFailEnterEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::PlayerBedFailEnterEvent(data)
    }
}
