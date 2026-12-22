use rocketmc_data::block_properties::SnifferEggLikeProperties;
use rocketmc_data::entity::EntityType;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::{self, Taggable};
use rocketmc_data::{BlockState, BlockStateId};
use rocketmc_macros::rocketmc_block;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockFlags;
use uuid::Uuid;

use crate::block::{
    BlockBehaviour, OnPlaceArgs, OnScheduledTickArgs, PathComputationType, PlacedArgs,
};
use crate::entity::r#type::from_type;

#[rocketmc_block("minecraft:sniffer_egg")]
pub struct SnifferEggBlock;

impl SnifferEggBlock {
    fn hatch_boost(
        world: &dyn rocketmc_world::world::BlockAccessor,
        pos: &rocketmc_util::math::position::BlockPos,
    ) -> bool {
        world
            .get_block(&pos.down())
            .has_tag(&tag::Block::MINECRAFT_SNIFFER_EGG_HATCH_BOOST)
    }

    /// Vanilla `SnifferEggBlock`: 20 minutes total for the two crack stages
    /// (12000 ticks each), halved to 10 minutes when hatching is boosted by
    /// a hatch-boost block (moss) below.
    const fn get_hatch_delay(boosted: bool) -> u16 {
        if boosted { 6000 } else { 12000 }
    }
}

impl BlockBehaviour for SnifferEggBlock {
    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let props = SnifferEggLikeProperties::default(args.block);
        props.to_state_id(args.block)
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        let boosted = Self::hatch_boost(args.world.as_ref(), args.position);
        let delay = Self::get_hatch_delay(boosted);
        args.world
            .schedule_block_tick(args.block, *args.position, delay, TickPriority::Normal);
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        let state_id = args.world.get_block_state_id(args.position);
        let mut props = SnifferEggLikeProperties::from_state_id(state_id);

        if props.hatch < 2 {
            props.hatch += 1;
            args.world.set_block_state(
                args.position,
                props.to_state_id(args.block),
                BlockFlags::NOTIFY_LISTENERS,
            );

            args.world.play_sound(
                Sound::BlockSnifferEggCrack,
                SoundCategory::Blocks,
                &args.position.to_f64(),
            );

            let boosted = Self::hatch_boost(args.world.as_ref(), args.position);
            let delay = Self::get_hatch_delay(boosted);
            args.world
                .schedule_block_tick(args.block, *args.position, delay, TickPriority::Normal);
        } else {
            args.world
                .break_block(args.position, None, BlockFlags::SKIP_DROPS);

            args.world.play_sound(
                Sound::BlockSnifferEggHatch,
                SoundCategory::Blocks,
                &args.position.to_f64(),
            );

            let sniffer = from_type(
                &EntityType::SNIFFER,
                args.position.to_centered_f64(),
                args.world,
                Uuid::new_v4(),
            );
            if let Some(mob) = sniffer.get_mob() {
                mob.spawn_as_baby();
            }
            args.world.spawn_entity(sniffer);
        }
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}
