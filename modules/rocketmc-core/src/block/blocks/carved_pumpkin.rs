use std::sync::Arc;

use rocketmc_data::{
    Block, BlockDirection, BlockId, BlockStateId, block_properties::WallTorchLikeProperties,
    entity::EntityType, world::WorldEvent,
};
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::world::BlockFlags;

use crate::{
    block::{BlockBehaviour, BlockMetadata, OnPlaceArgs, PlacedArgs, PlayerPlacedArgs},
    entity::{
        Entity, EntityBase,
        passive::{
            copper_golem::WeatherState, iron_golem::IronGolemEntity, snow_golem::SnowGolemEntity,
        },
    },
    world::World,
};

pub struct GolemPattern {
    entity_type: &'static EntityType,
    blocks: Vec<BlockPos>,
    base: BlockPos,
    /// Copper golems only: (weathering stage, waxed) taken from the copper block used.
    copper: Option<(WeatherState, bool)>,
}

/// Weathering stage and waxed flag for the copper blocks a copper golem can be built from.
fn copper_block_state(block: &Block) -> Option<(WeatherState, bool)> {
    Some(match block.name {
        "copper_block" => (WeatherState::Unaffected, false),
        "exposed_copper" => (WeatherState::Exposed, false),
        "weathered_copper" => (WeatherState::Weathered, false),
        "oxidized_copper" => (WeatherState::Oxidized, false),
        "waxed_copper_block" => (WeatherState::Unaffected, true),
        "waxed_exposed_copper" => (WeatherState::Exposed, true),
        "waxed_weathered_copper" => (WeatherState::Weathered, true),
        "waxed_oxidized_copper" => (WeatherState::Oxidized, true),
        _ => return None,
    })
}

// Mojang uses some BlockPattern magic, way too complex tbh
#[must_use]
pub fn find_golem_pattern(world: &Arc<World>, pos: &BlockPos) -> Option<GolemPattern> {
    let down_pos = pos.down();
    let upper = world.get_block(&down_pos);
    let lower = world.get_block(&down_pos.down());

    // Vanilla: a carved pumpkin or jack o'lantern on a copper block makes a copper golem.
    if let Some(copper) = copper_block_state(upper) {
        return Some(GolemPattern {
            entity_type: &EntityType::COPPER_GOLEM,
            blocks: vec![*pos, down_pos],
            base: down_pos,
            copper: Some(copper),
        });
    }

    if upper == &Block::SNOW_BLOCK && lower == &Block::SNOW_BLOCK {
        return Some(GolemPattern {
            entity_type: &EntityType::SNOW_GOLEM,
            blocks: vec![*pos, down_pos, down_pos.down()],
            base: down_pos.down(),
            copper: None,
        });
    }

    if upper != &Block::IRON_BLOCK || lower != &Block::IRON_BLOCK {
        return None;
    }

    for dir in [BlockDirection::North, BlockDirection::West] {
        let arm1 = down_pos.offset(dir.to_offset());
        let arm2 = down_pos.offset(dir.opposite().to_offset());
        let above_arm1 = arm1.up();
        let above_arm2 = arm2.up();
        let below_arm1 = arm1.down();
        let below_arm2 = arm2.down();

        if world.get_block(&arm1) == &Block::IRON_BLOCK
            && world.get_block(&arm2) == &Block::IRON_BLOCK
            && world.get_block_state(&above_arm1).is_air()
            && world.get_block_state(&above_arm2).is_air()
            && world.get_block_state(&below_arm1).is_air()
            && world.get_block_state(&below_arm2).is_air()
        {
            return Some(GolemPattern {
                entity_type: &EntityType::IRON_GOLEM,
                blocks: vec![*pos, down_pos, down_pos.down(), arm1, arm2],
                base: down_pos.down(),
                copper: None,
            });
        }
    }

    None
}

fn spawn_golem(world: &Arc<World>, pattern: &GolemPattern) {
    for &pos in &pattern.blocks {
        let state_id = world.get_block_state_id(&pos);
        world.set_block_state(
            &pos,
            Block::AIR.default_state.id,
            BlockFlags::NOTIFY_LISTENERS,
        );
        world.sync_world_event(
            WorldEvent::ParticlesDestroyBlock,
            pos,
            i32::from(state_id.as_u16()),
        );
    }

    let mut spawn_pos = pattern.base.to_centered_f64();
    spawn_pos.y = f64::from(pattern.base.0.y) + 0.05;
    if let Some((weather, waxed)) = pattern.copper {
        let golem = crate::entity::r#type::from_type(
            &EntityType::COPPER_GOLEM,
            spawn_pos,
            world,
            uuid::Uuid::new_v4(),
        );
        if let Some(copper_golem) = golem.get_mob().and_then(|mob| {
            mob.cast_any()
                .downcast_ref::<crate::entity::passive::copper_golem::CopperGolemEntity>()
        }) {
            copper_golem.set_weather_state(weather);
            if waxed {
                // -2 is the "waxed, never weathers" marker used by the honeycomb interaction.
                copper_golem
                    .next_weathering_tick
                    .store(-2, std::sync::atomic::Ordering::Relaxed);
            }
        }
        world.spawn_entity(golem);
        world.play_sound(
            rocketmc_data::sound::Sound::EntityCopperGolemSpawn,
            rocketmc_data::sound::SoundCategory::Neutral,
            &spawn_pos,
        );
        for &pos in &pattern.blocks {
            world.update_neighbors(&pos, None);
        }
        return;
    }
    let entity = Entity::new(world.clone(), spawn_pos, pattern.entity_type);
    let golem: Arc<dyn EntityBase> = if pattern.entity_type == &EntityType::SNOW_GOLEM {
        SnowGolemEntity::new(entity)
    } else {
        IronGolemEntity::new(entity)
    };
    world.spawn_entity(golem);

    for &pos in &pattern.blocks {
        world.update_neighbors(&pos, None);
    }
}

pub struct CarvedPumpkinBlock;

impl BlockMetadata for CarvedPumpkinBlock {
    fn ids() -> Box<[BlockId]> {
        [BlockId::JACK_O_LANTERN, BlockId::CARVED_PUMPKIN].into()
    }
}

impl BlockBehaviour for CarvedPumpkinBlock {
    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut props = WallTorchLikeProperties::default(args.block);
        props.facing = args
            .player
            .living_entity
            .entity
            .get_horizontal_facing()
            .opposite();
        props.to_state_id(args.block)
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        if Block::from_state_id(args.old_state_id) == args.block {
            return;
        }
        if let Some(pattern) = find_golem_pattern(args.world, args.position) {
            spawn_golem(args.world, &pattern);
        }
    }

    fn player_placed(&self, args: PlayerPlacedArgs<'_>) {
        if let Some(pattern) = find_golem_pattern(args.world, args.position) {
            // Fires for every built golem, snow golems included.
            args.player.trigger_advancement(
                crate::entity::player::advancement::trigger::AdvancementTrigger::SummonedEntity {
                    entity_type: format!("minecraft:{}", pattern.entity_type.resource_name),
                },
            );
        }
    }
}
