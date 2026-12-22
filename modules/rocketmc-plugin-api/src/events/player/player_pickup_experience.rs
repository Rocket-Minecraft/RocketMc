use crate::wit::rocketmc::plugin::event::{Event, EventType, PlayerPickupExperienceEventData};

use super::super::FromIntoEvent;

/// An event that occurs when a player is about to absorb an experience orb.
/// Cancelling leaves the orb in the world; `amount` can be changed.
pub struct PlayerPickupExperienceEvent;
impl FromIntoEvent for PlayerPickupExperienceEvent {
    const EVENT_TYPE: EventType = EventType::PlayerPickupExperienceEvent;
    type Data = PlayerPickupExperienceEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::PlayerPickupExperienceEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::PlayerPickupExperienceEvent(data)
    }
}
