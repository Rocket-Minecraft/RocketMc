use crate::wit::rocketmc::plugin::event::{Event, EventType, PlayerItemCooldownEventData};

use super::super::FromIntoEvent;

/// An event that occurs when an item cooldown is about to start for a player. The duration (ticks) can be changed; cancelling skips the cooldown.
pub struct PlayerItemCooldownEvent;
impl FromIntoEvent for PlayerItemCooldownEvent {
    const EVENT_TYPE: EventType = EventType::PlayerItemCooldownEvent;
    type Data = PlayerItemCooldownEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::PlayerItemCooldownEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::PlayerItemCooldownEvent(data)
    }
}
