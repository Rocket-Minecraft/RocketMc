use std::sync::Arc;

use rocketmc_data::translation;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::text::TextComponent;

use crate::entity::player::Player;

use crate::entity::vehicle::container::{self, ChestVehicleInventory};

#[derive(Clone)]
pub(super) struct ChestMinecart {
    inventory: Arc<ChestVehicleInventory>,
}

impl ChestMinecart {
    pub(super) fn new() -> Self {
        Self {
            inventory: Arc::new(ChestVehicleInventory::new(27)),
        }
    }

    pub(super) const fn inventory(&self) -> &Arc<ChestVehicleInventory> {
        &self.inventory
    }

    pub(super) fn interact(&self, entity: &crate::entity::Entity, player: &Arc<Player>) -> bool {
        container::open(
            entity,
            player,
            &self.inventory,
            TextComponent::translate_cross(
                translation::java::ENTITY_MINECRAFT_CHEST_MINECART,
                translation::bedrock::ENTITY_CHEST_MINECART_NAME,
                [],
            ),
            false,
        )
    }

    pub(super) fn write_nbt(&self, nbt: &mut NbtCompound) {
        self.inventory.write_nbt(nbt);
    }

    pub(super) fn read_nbt(&self, nbt: &NbtCompound) {
        self.inventory.read_nbt(nbt);
    }
}
