use std::sync::Arc;

use crate::block::blocks::weathering_copper::{
    ChangeOverTimeBlock, WeatherState, WeatheringCopper, change_over_time, get_chance_modifier,
    get_first, get_next, get_previous, get_weather_state,
};
use crate::block::{
    BlockBehaviour, EmitsRedstonePowerArgs, GetRedstonePowerArgs, GetStateForNeighborUpdateArgs,
    OnPlaceArgs, OnProjectileHitArgs, OnScheduledTickArgs, OnStateReplacedArgs,
    PathComputationType, PlacedArgs, RandomTickArgs,
};
use crate::entity::EntityBase;
use crate::world::World;
use rocketmc_data::block_properties::LightningRodLikeProperties;
use rocketmc_data::fluid::Fluid;
use rocketmc_data::world::WorldEvent;
use rocketmc_data::{Block, BlockState, BlockStateId, FacingExt};
use rocketmc_macros::rocketmc_block_from_tag;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockFlags;

#[rocketmc_block_from_tag("minecraft:lightning_rods")]
pub struct LightningRodBlock;

impl ChangeOverTimeBlock<WeatherState> for LightningRodBlock {
    fn get_age(&self, block: &Block) -> Option<WeatherState> {
        get_weather_state(block)
    }

    fn get_chance_modifier(&self, age: WeatherState) -> f32 {
        get_chance_modifier(age)
    }

    fn get_next(&self, block: &Block) -> Option<&'static Block> {
        get_next(block)
    }

    fn get_previous(&self, block: &Block) -> Option<&'static Block> {
        get_previous(block)
    }

    fn get_first(&self, block: &Block) -> Option<&'static Block> {
        get_first(block)
    }
}

impl WeatheringCopper for LightningRodBlock {}

impl LightningRodBlock {
    pub fn trigger(world: &Arc<World>, pos: &BlockPos) {
        let (block, state_id) = world.get_block_and_state_id(pos);
        let mut props = LightningRodLikeProperties::from_state_id(state_id);
        if !props.powered {
            props.powered = true;
            world.set_block_state(pos, props.to_state_id(block), BlockFlags::NOTIFY_ALL);

            Self::update_neighbors(world, pos, props);

            // In vanilla, it stays powered for 8 ticks (4 redstone ticks) before scheduled tick turns it off.
            world.schedule_block_tick(block, *pos, 8, TickPriority::Normal);

            let axis_data = match props.facing.to_block_direction().to_axis() {
                rocketmc_data::block_properties::Axis::X => 0,
                rocketmc_data::block_properties::Axis::Y => 1,
                rocketmc_data::block_properties::Axis::Z => 2,
            };
            world.sync_world_event(WorldEvent::ParticlesElectricSpark, *pos, axis_data);
        }
    }

    fn update_neighbors(world: &Arc<World>, pos: &BlockPos, props: LightningRodLikeProperties) {
        // The block it is attached to is in the opposite of the facing direction
        let attached_pos = pos.offset(props.facing.opposite().to_block_direction().to_offset());
        world.update_neighbors(&attached_pos, None);
    }
}

impl BlockBehaviour for LightningRodBlock {
    /// Vanilla `LightningRodBlock.onProjectileHit`: a Channeling trident that
    /// hits a lightning rod during a thunderstorm calls down a lightning bolt
    /// at the rod (the bolt powers the rod through its own spawn handling) and
    /// plays `item.trident.thunder` in the weather category at volume 5.
    fn on_projectile_hit(&self, args: OnProjectileHitArgs<'_>) {
        if !args.world.is_thundering() {
            return;
        }
        let Some(trident) = args
            .projectile
            .cast_any()
            .downcast_ref::<crate::entity::projectile::trident::TridentEntity>()
        else {
            return;
        };
        if !trident.has_channeling() || !args.world.can_see_sky(args.position) {
            return;
        }

        let rod_pos = *args.position;
        let bolt_pos = Vector3::new(
            f64::from(rod_pos.0.x) + 0.5,
            f64::from(rod_pos.0.y),
            f64::from(rod_pos.0.z) + 0.5,
        );
        let cause = trident
            .get_projectile_owner()
            .and_then(|owner| owner.get_player(args.world));
        args.world
            .clone()
            .strike_lightning_with_cause(bolt_pos, false, cause.as_ref());

        args.world.play_sound_fine(
            rocketmc_data::sound::Sound::ItemTridentThunder,
            rocketmc_data::sound::SoundCategory::Weather,
            &bolt_pos,
            5.0,
            1.0,
        );
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        if args.block != Block::from_state_id(args.old_state_id) {
            let mut props = LightningRodLikeProperties::from_state_id(args.state_id);
            if props.powered
                && !args
                    .world
                    .is_block_tick_scheduled(args.position, args.block)
            {
                props.powered = false;
                args.world.set_block_state(
                    args.position,
                    props.to_state_id(args.block),
                    BlockFlags::NOTIFY_LISTENERS | BlockFlags::FORCE_STATE,
                );
            }
        }
    }

    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut props = LightningRodLikeProperties::default(args.block);
        props.facing = args.direction.to_facing().opposite();
        props.waterlogged = args.replacing.water_source();
        props.to_state_id(args.block)
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        let props = LightningRodLikeProperties::from_state_id(args.state_id);
        if props.waterlogged {
            args.world.schedule_fluid_tick(
                &Fluid::WATER,
                *args.position,
                Fluid::WATER.flow_speed as u16,
                TickPriority::Normal,
            );
        }
        args.state_id
    }

    fn emits_redstone_power(&self, _args: EmitsRedstonePowerArgs<'_>) -> bool {
        true
    }

    fn get_weak_redstone_power(&self, args: GetRedstonePowerArgs<'_>) -> u8 {
        let props = LightningRodLikeProperties::from_state_id(args.state.id);
        if props.powered { 15 } else { 0 }
    }

    fn get_strong_redstone_power(&self, args: GetRedstonePowerArgs<'_>) -> u8 {
        let props = LightningRodLikeProperties::from_state_id(args.state.id);
        // It emits strong power only in its facing direction (the direction pointing outward)
        if props.powered && props.facing.to_block_direction() == args.direction {
            15
        } else {
            0
        }
    }

    fn on_scheduled_tick(&self, args: OnScheduledTickArgs<'_>) {
        let state = args.world.get_block_state(args.position);
        let mut props = LightningRodLikeProperties::from_state_id(state.id);
        if props.powered {
            props.powered = false;
            args.world.set_block_state(
                args.position,
                props.to_state_id(args.block),
                BlockFlags::NOTIFY_ALL,
            );
            Self::update_neighbors(args.world, args.position, props);
        }
    }

    fn random_tick(&self, args: RandomTickArgs<'_>) {
        change_over_time(args.world, args.position, args.block);
    }

    fn on_state_replaced(&self, args: OnStateReplacedArgs<'_>) {
        let props = LightningRodLikeProperties::from_state_id(args.old_state_id);
        if props.powered {
            Self::update_neighbors(args.world, args.position, props);
        }
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}
