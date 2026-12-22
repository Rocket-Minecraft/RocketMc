use rand::{RngExt, rng};
use rocketmc_util::math::vector3::Vector3;
use std::sync::{Arc, atomic::Ordering};

use crate::entity::player::Player;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::sound::Sound;
use rocketmc_data::statistic::StatisticCategory;

use crate::entity::Entity;
use crate::entity::EntityBase;
use crate::entity::projectile::ThrownItemEntity;
use crate::entity::projectile::wind_charge::{WIND_CHARGE_GRAVITY, WindChargeEntity};
use crate::item::{ItemBehaviour, ItemMetadata};

pub struct WindChargeItem;

impl ItemMetadata for WindChargeItem {
    fn ids() -> Box<[u16]> {
        [Item::WIND_CHARGE.id].into()
    }
}

const POWER: f32 = 1.5;
const THROW_SOUND_VOLUME: f32 = 0.5;

impl ItemBehaviour for WindChargeItem {
    fn normal_use(&self, item: &Item, player: &Player) {
        let (yaw, pitch) = player.rotation();
        self.normal_use_with_hand(item, player, yaw, pitch, rocketmc_util::Hand::Right);
    }

    fn normal_use_with_hand(
        &self,
        _item: &Item,
        player: &Player,
        yaw: f32,
        pitch: f32,
        hand: rocketmc_util::Hand,
    ) {
        let mut stack = match hand {
            rocketmc_util::Hand::Right => player.inventory.held_item(),
            rocketmc_util::Hand::Left => player.inventory.off_hand_item(),
        };
        if stack.is_empty() || stack.item.id != Item::WIND_CHARGE.id {
            return;
        }

        let world = player.world();
        let position = player.eye_position();

        world.play_sound_fine(
            Sound::EntityWindChargeThrow,
            rocketmc_data::sound::SoundCategory::Neutral,
            &player.position(),
            THROW_SOUND_VOLUME,
            0.4 / (rng().random::<f32>() * 0.4 + 0.8),
        );

        let entity = Entity::new(world.clone(), position, &EntityType::WIND_CHARGE);

        let wind_charge = ThrownItemEntity::new(entity, player.get_entity(), WIND_CHARGE_GRAVITY);
        wind_charge.entity.pos.store(position);
        wind_charge.set_velocity_from(pitch, yaw, 0.0, POWER, 1.0);

        // Vanilla `Projectile.shootFromRotation`: the thrower's known movement
        // is added to the projectile (vertical part only while airborne).
        let thrower = player.get_entity();
        let carried = thrower.known_movement();
        let carried_y = if thrower.on_ground.load(Ordering::Relaxed) {
            0.0
        } else {
            carried.y
        };
        let launch = wind_charge.entity.velocity.load();
        wind_charge.entity.velocity.store(Vector3::new(
            launch.x + carried.x,
            launch.y + carried_y,
            launch.z + carried.z,
        ));

        world.spawn_entity(Arc::new(WindChargeEntity::new_normal(wind_charge)));

        let item_id = stack.item.id;
        stack.decrement_unless_creative(player.gamemode.load(), 1);
        match hand {
            rocketmc_util::Hand::Right => player.inventory.set_held_item(stack),
            rocketmc_util::Hand::Left => player
                .inventory
                .set_stack_in_hand(rocketmc_util::Hand::Left, stack),
        }
        player.increment_stat(StatisticCategory::Used, i32::from(item_id), 1);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
