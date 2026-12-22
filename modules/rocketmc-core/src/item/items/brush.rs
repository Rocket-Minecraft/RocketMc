use std::any::Any;

use crate::block::entities::brushable_block::BrushableBlockBlockEntity;
use crate::block::registry::BlockActionResult;
use crate::entity::player::Player;
use crate::item::{ItemBehaviour, ItemMetadata};
use crate::server::Server;
use rocketmc_data::Block;
use rocketmc_data::BlockDirection;
use rocketmc_data::BlockId;
use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_util::GameMode;
use rocketmc_util::Hand;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;

pub struct BrushItem;

impl ItemMetadata for BrushItem {
    fn ids() -> Box<[u16]> {
        Box::new([Item::BRUSH.id])
    }
}

impl BrushItem {
    /// Vanilla `BrushItem.USE_DURATION`.
    pub const USE_DURATION: i32 = 200;
}

impl ItemBehaviour for BrushItem {
    /// Vanilla `BrushItem.useOn`: using the brush only starts the item use
    /// (the hold-to-brush animation); every stage advance happens from the
    /// stroke ticks in [`Self::on_use_tick`].
    fn use_on_block(
        &self,
        item: &mut ItemStack,
        player: &Player,
        _location: BlockPos,
        _face: BlockDirection,
        _cursor_pos: Vector3<f32>,
        _block: &Block,
        _server: &Server,
    ) -> BlockActionResult {
        let (start_pos, end_pos) = self.get_start_and_end_pos(player);
        let world = player.world();
        if world
            .raycast(start_pos, end_pos, |pos, world| {
                world.get_block(pos) != &Block::AIR
            })
            .is_some()
        {
            player
                .living_entity
                .set_active_hand(Hand::Right, item.clone(), Self::USE_DURATION);
        }

        BlockActionResult::Consume
    }

    /// Vanilla `BrushItem.onUseTick`: while the brush is in use, every
    /// `timeElapsed % 10 == 5` tick is a brush stroke — sound plus one
    /// `BrushableBlockEntity.brush` step. Ten strokes (about 96 held ticks)
    /// complete the brushing.
    fn on_use_tick(&self, stack: &ItemStack, player: &Player, remaining_use_ticks: i32) {
        if remaining_use_ticks < 0 {
            player.living_entity.clear_active_hand();
            return;
        }
        let (start_pos, end_pos) = self.get_start_and_end_pos(player);
        let world = player.world();
        let Some((pos, direction)) = world.raycast(start_pos, end_pos, |pos, world| {
            world.get_block(pos) != &Block::AIR
        }) else {
            // Vanilla re-raycasts every tick and stops using the brush once
            // the player looks away from a block.
            player.living_entity.clear_active_hand();
            return;
        };

        let time_elapsed = Self::USE_DURATION - remaining_use_ticks + 1;
        // `isLastTickBeforeBackswing`
        if time_elapsed % 10 != 5 {
            return;
        }

        let block = Block::from_state_id(world.get_block_state_id(&pos));
        let brush_sound = match block.id {
            id if id == BlockId::SUSPICIOUS_SAND => Sound::ItemBrushBrushingSand,
            id if id == BlockId::SUSPICIOUS_GRAVEL => Sound::ItemBrushBrushingGravel,
            _ => Sound::ItemBrushBrushingGeneric,
        };
        world.play_sound(brush_sound, SoundCategory::Blocks, &pos.to_centered_f64());

        if block.id != BlockId::SUSPICIOUS_SAND && block.id != BlockId::SUSPICIOUS_GRAVEL {
            return;
        }
        let Some(block_entity) = world.get_block_entity(&pos) else {
            return;
        };
        let Some(brushable) = block_entity
            .as_any()
            .downcast_ref::<BrushableBlockBlockEntity>()
        else {
            return;
        };

        if let Some(player_arc) = world.get_player_by_uuid(player.gameprofile.id)
            && let Some(server) = world.server.upgrade()
        {
            let mut event = crate::plugin::api::events::block::block_brush::BlockBrushEvent::new(
                pos,
                world.clone(),
                player_arc,
                stack.clone(),
            );
            server.plugin_manager.fire_blocking(&server, &mut event);
            if event.cancelled {
                return;
            }
        }

        let completed = brushable.brush(&world, Some(player), direction);
        if completed && player.gamemode.load() != GameMode::Creative {
            let hand = player
                .living_entity
                .active_hand
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .unwrap_or(Hand::Right);
            let equipment_slot = match hand {
                Hand::Left => EquipmentSlot::OFF_HAND,
                Hand::Right => EquipmentSlot::MAIN_HAND,
            };
            // Vanilla hurts the brush once per completed brushing, not per
            // stroke (`itemStack.hurtAndBreak(1, ...)` on completion).
            player.damage_item_in_slot(&equipment_slot, 1);
        }
    }

    fn get_use_duration(&self) -> i32 {
        Self::USE_DURATION
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
