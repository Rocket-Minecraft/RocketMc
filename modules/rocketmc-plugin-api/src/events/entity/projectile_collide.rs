use crate::wit::rocketmc::plugin::event::{Event, EventType, ProjectileCollideEventData};

use super::super::FromIntoEvent;

/// Event triggered when a projectile is about to hit an entity. Cancelling lets it pass through.
pub struct ProjectileCollideEvent;
impl FromIntoEvent for ProjectileCollideEvent {
    const EVENT_TYPE: EventType = EventType::ProjectileCollideEvent;
    type Data = ProjectileCollideEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::ProjectileCollideEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::ProjectileCollideEvent(data)
    }
}
