use crate::wit::rocketmc::plugin::event::{Event, EventType, PlayerEquipmentChangeEventData};

use super::super::FromIntoEvent;

/// An event that occurs when the item in a player's main hand or offhand changes.
pub struct PlayerEquipmentChangeEvent;
impl FromIntoEvent for PlayerEquipmentChangeEvent {
    const EVENT_TYPE: EventType = EventType::PlayerEquipmentChangeEvent;
    type Data = PlayerEquipmentChangeEventData;

    fn data_from_event(event: Event) -> Self::Data {
        match event {
            Event::PlayerEquipmentChangeEvent(data) => data,
            _ => panic!("unexpected event"),
        }
    }

    fn data_into_event(data: Self::Data) -> Event {
        Event::PlayerEquipmentChangeEvent(data)
    }
}
