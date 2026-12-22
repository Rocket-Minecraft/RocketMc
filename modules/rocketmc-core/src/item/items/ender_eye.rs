use std::sync::Arc;

use crate::block::registry::BlockActionResult;
use crate::entity::Entity;
use crate::entity::EntityBase;
use crate::entity::projectile::eye_of_ender::EyeOfEnder;
use crate::item::{ItemBehaviour, ItemMetadata};
use crate::server::Server;
use crate::world::World;
use crate::world::portal::end::EndPortal;
use rocketmc_data::BlockId;
use rocketmc_data::block_properties::EndPortalFrameLikeProperties;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::statistic::StatisticCategory;
use rocketmc_data::structures::StructureSet;
use rocketmc_data::world::WorldEvent;
use rocketmc_data::{Block, BlockDirection};
use rocketmc_util::Hand;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::generation::generator::structure_finder::{
    StructureSearch, find_nearest_structure,
};
use rocketmc_world::world::BlockFlags;

use crate::entity::player::Player;
use crate::plugin::api::events::world::portal_create::{PortalCreateEvent, PortalType};

pub struct EnderEyeItem;

impl ItemMetadata for EnderEyeItem {
    fn ids() -> Box<[u16]> {
        [Item::ENDER_EYE.id].into()
    }
}

impl ItemBehaviour for EnderEyeItem {
    fn use_on_block(
        &self,
        item: &mut ItemStack,
        player: &Player,
        location: BlockPos,
        _face: BlockDirection,
        _cursor_pos: Vector3<f32>,
        block: &Block,
        _server: &Server,
    ) -> BlockActionResult {
        if block.id != BlockId::END_PORTAL_FRAME {
            return BlockActionResult::Pass;
        }

        let world = player.world();
        let state_id = world.get_block_state_id(&location);

        // Skip if the frame already holds an eye.
        let mut props = EndPortalFrameLikeProperties::from_state_id(state_id);
        if props.eye {
            return BlockActionResult::Pass;
        }
        props.eye = true;
        let new_state_id = props.to_state_id(block);

        world.set_block_state(&location, new_state_id, BlockFlags::NOTIFY_LISTENERS);
        world.update_neighbour_for_output_signal(&location, block);
        // Consume one item.
        item.decrement_unless_creative(player.gamemode.load(), 1);
        world.sync_world_event(WorldEvent::EndPortalFrameFill, location, 0);

        // Try to complete the portal.
        if let Some(mid_pos) = EndPortal::get_new_portal(&world, location) {
            let mut portal_cancelled = false;
            if let Some(server) = world.server.upgrade() {
                let mut portal_event = PortalCreateEvent::new(location, PortalType::End);
                server
                    .plugin_manager
                    .fire_blocking(&server, &mut portal_event);
                portal_cancelled = portal_event.cancelled;
            }
            if !portal_cancelled {
                EndPortal::create_portal(&world, mid_pos);
            }
        }

        BlockActionResult::Success
    }

    fn normal_use_with_hand(&self, item: &Item, player: &Player, yaw: f32, pitch: f32, hand: Hand) {
        let world = player.world();

        let (start_pos, end_pos) = self.get_start_and_end_pos_with_rotation(player, yaw, pitch);
        let hit = world.clip(&rocketmc_world::clip::ClipContext::new(
            start_pos,
            end_pos,
            rocketmc_world::clip::ClipBlock::Outline,
            rocketmc_world::clip::ClipFluid::None,
        ));
        if !hit.is_miss && world.get_block(&hit.block_pos) == &Block::END_PORTAL_FRAME {
            return;
        }

        let origin = player.get_entity().block_pos.load();
        let target_block_pos = find_stronghold(&world, origin);

        let Some(target) = target_block_pos else {
            return;
        };

        let pos = player.get_entity().pos.load();
        let spawn_pos = Vector3::new(
            pos.x,
            pos.y + f64::from(player.get_entity().entity_dimension.load().height) * 0.5,
            pos.z,
        );

        let entity = Entity::new(world.clone(), spawn_pos, &EntityType::EYE_OF_ENDER);
        let eye = Arc::new(EyeOfEnder::new(entity));

        let target_vec = Vector3::new(
            f64::from(target.0.x),
            f64::from(target.0.y),
            f64::from(target.0.z),
        );
        eye.signal_to(target_vec);

        world.spawn_entity(eye);

        let sound_pitch = 0.33f32 + rand::random::<f32>() * (0.5 - 0.33);
        world.play_sound_fine(
            Sound::EntityEnderEyeLaunch,
            SoundCategory::Neutral,
            &player.position(),
            1.0,
            sound_pitch,
        );

        player.trigger_advancement(
            crate::entity::player::advancement::trigger::AdvancementTrigger::LaunchedEyeOfEnder,
        );
        let mut stack = player.inventory.get_stack_in_hand(hand);
        stack.decrement_unless_creative(player.gamemode.load(), 1);
        player.inventory.set_stack_in_hand(hand, stack);
        player.increment_stat(StatisticCategory::Used, i32::from(item.id), 1);
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn find_stronghold(world: &Arc<World>, origin: BlockPos) -> Option<BlockPos> {
    let level = &world.level;
    let generator = level.world_gen();
    let seed = level.seed.0;

    let global_cache = generator.global_structure_cache()?;

    let strongholds = StructureSet::get("strongholds")?;

    // Pending positions leave the eye unthrown and unconsumed, so the player can retry
    match find_nearest_structure(
        origin,
        &[&strongholds.placement],
        100, // max search radius in chunks, matches vanilla default
        seed as i64,
        global_cache,
    ) {
        StructureSearch::Found(pos) => Some(pos),
        StructureSearch::NotFound | StructureSearch::Pending => None,
    }
}
