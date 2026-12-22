use std::sync::Arc;

use rocketmc_data::block_properties::DecoratedPotLikeProperties;
use rocketmc_data::fluid::Fluid;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::{BlockState, BlockStateId};
use rocketmc_macros::rocketmc_block;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockFlags;

use crate::block::entities::decorated_pot::DecoratedPotBlockEntity;
use crate::block::registry::BlockActionResult;
use crate::block::{
    BlockBehaviour, BrokenArgs, GetComparatorOutputArgs, GetStateForNeighborUpdateArgs,
    NormalUseArgs, OnPlaceArgs, OnProjectileHitArgs, PathComputationType, PlacedArgs,
    PlayerPlacedArgs, UseWithItemArgs,
};
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::tag::NbtTag;
use rocketmc_util::math::position::BlockPos;

use crate::entity::player::Player;
use crate::world::World;

#[rocketmc_block("minecraft:decorated_pot")]
pub struct DecoratedPotBlock;

impl BlockBehaviour for DecoratedPotBlock {
    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let mut props = DecoratedPotLikeProperties::from_state_id(args.block.default_state.id);
        props.facing = args.player.living_entity.entity.get_horizontal_facing();
        props.waterlogged = args.replacing.water_source();
        props.to_state_id(args.block)
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        let props = DecoratedPotLikeProperties::from_state_id(args.state_id);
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

    fn placed(&self, args: PlacedArgs<'_>) {
        let entity = DecoratedPotBlockEntity::new(*args.position);
        args.world.add_block_entity(Arc::new(entity));
    }

    fn player_placed(&self, args: PlayerPlacedArgs<'_>) {
        // 26.3 `minecraft:provides_pottery_pattern`: a pot item carrying the
        // component places a pot decorated with that pattern on all four
        // sides. The legacy `pot_decorations` component still applies as-is.
        let stack = args.player.inventory().held_item();
        let sherds: Option<Vec<std::borrow::Cow<'static, str>>> =
            if let Some(provided) = stack.get_data_component::<
                rocketmc_data::data_component_impl::ProvidesPotteryPatternImpl,
            >() {
                Some(vec![provided.pattern.clone(); 4])
            } else if let Some(decorations) = stack.get_data_component::<
                rocketmc_data::data_component_impl::PotDecorationsImpl,
            >() {
                (!decorations.sherds.is_empty()).then(|| decorations.sherds.clone())
            } else {
                None
            };
        let Some(sherds) = sherds else {
            return;
        };
        if let Some(block_entity) = args.world.get_block_entity(args.position)
            && let Some(pot_entity) = block_entity
                .as_any()
                .downcast_ref::<DecoratedPotBlockEntity>()
        {
            let tags: Vec<NbtTag> = sherds
                .into_iter()
                .map(|sherd| NbtTag::String(sherd.to_string().into()))
                .collect();
            *pot_entity
                .sherds
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tags);
            args.world.update_block_entity(&block_entity);
        }
    }

    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        if args.item_stack.item_count == 0 {
            return self.normal_use(NormalUseArgs {
                server: args.server,
                world: args.world,
                block: args.block,
                position: args.position,
                player: args.player,
                hit: args.hit,
            });
        }

        if let Some(block_entity) = args.world.get_block_entity(args.position)
            && let Some(pot_entity) = block_entity
                .as_any()
                .downcast_ref::<DecoratedPotBlockEntity>()
        {
            // Vanilla `DecoratedPotBlock.useItemOn` reads through
            // `getTheItem()`, which unpacks the pending loot table first.
            pot_entity.unpack_loot(args.world, args.position, Some(args.player.as_ref()));

            if pot_entity.try_insert_item(args.item_stack, 1) {
                args.world.play_sound(
                    Sound::BlockDecoratedPotInsert,
                    SoundCategory::Blocks,
                    &args.position.to_f64(),
                );
                // Vanilla `BlockEntity.setChanged` notifies comparators.
                args.world
                    .update_neighbour_for_output_signal(args.position, args.block);
            } else {
                args.world.play_sound(
                    Sound::BlockDecoratedPotInsertFail,
                    SoundCategory::Blocks,
                    &args.position.to_f64(),
                );
            }
            return BlockActionResult::Success;
        }

        BlockActionResult::Pass
    }

    fn normal_use(&self, args: NormalUseArgs<'_>) -> BlockActionResult {
        args.world.play_sound(
            Sound::BlockDecoratedPotInsertFail,
            SoundCategory::Blocks,
            &args.position.to_f64(),
        );
        BlockActionResult::Success
    }

    fn broken(&self, _args: BrokenArgs<'_>) {
        // The pot's contents (including deferred loot) drop through
        // `DecoratedPotBlockEntity::on_block_replaced`, vanilla's
        // `BlockEntity.preRemoveSideEffects`; by the time this hook runs the
        // block entity is already gone.
    }

    fn on_projectile_hit(&self, args: OnProjectileHitArgs<'_>) {
        // Vanilla `DecoratedPotBlock.onProjectileHit`: the pot is first set
        // `cracked` (the loot table turns that state into the four sherds)
        // and then destroyed with drops - the contained item included.
        let mut props = DecoratedPotLikeProperties::from_state_id(args.state.id);
        props.cracked = true;
        args.world.set_block_state(
            args.position,
            props.to_state_id(args.block),
            BlockFlags::NOTIFY_ALL,
        );
        args.world
            .break_block(args.position, None, BlockFlags::NOTIFY_ALL);
    }

    fn get_comparator_output(&self, args: GetComparatorOutputArgs<'_>) -> Option<u8> {
        if let Some(block_entity) = args.world.get_block_entity(args.position)
            && let Some(pot_entity) = block_entity
                .as_any()
                .downcast_ref::<DecoratedPotBlockEntity>()
        {
            // Vanilla reads the comparator output through the container's
            // single item, which unpacks the loot table first.
            pot_entity.unpack_loot(args.world, args.position, None);
            Some(pot_entity.get_comparator_output())
        } else {
            Some(0)
        }
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}

/// Vanilla `DecoratedPotBlock.playerWillDestroy`: a pot broken with a tool
/// in the `minecraft:breaks_decorated_pots` item tag — and without an
/// enchantment from `minecraft:prevents_decorated_pot_shattering` (silk
/// touch) — is set `cracked` before the block is removed, so the block loot
/// table takes the sherds branch (the `minecraft:sherds` dynamic drop: the
/// four sherds of the pot) instead of dropping the intact pot item.
/// `ServerPlayerGameMode.destroyBlock` runs this for every player break
/// (creative, instant-break and finished digging).
pub fn player_will_destroy(world: &Arc<World>, position: &BlockPos, player: &Player) {
    let (block, state_id) = world.get_block_and_state_id(position);
    if block.id != rocketmc_data::BlockId::DECORATED_POT {
        return;
    }

    let tool = player.inventory().held_item();
    if !tool
        .item
        .has_tag(&tag::Item::MINECRAFT_BREAKS_DECORATED_POTS)
    {
        return;
    }

    // Vanilla `EnchantmentHelper.hasTag(tool, PREVENTS_DECORATED_POT_SHATTERING)`:
    // any enchantment on the tool that is in the shattering-prevention tag
    // (silk touch) keeps the pot intact.
    let mut prevents_shattering = false;
    crate::enchantment::helper::EnchantmentHelper::run_iteration_on_item(
        &tool,
        |enchantment, _| {
            prevents_shattering |=
                enchantment.has_tag(&tag::Enchantment::MINECRAFT_PREVENTS_DECORATED_POT_SHATTERING);
        },
    );
    if prevents_shattering {
        return;
    }

    let mut props = DecoratedPotLikeProperties::from_state_id(state_id);
    if props.cracked {
        return;
    }
    props.cracked = true;
    // Vanilla `level.setBlock(pos, nextState, 260)` — a client-only state
    // update; the block id does not change, so no added callbacks fire.
    world.set_block_state(
        position,
        props.to_state_id(block),
        BlockFlags::NOTIFY_LISTENERS,
    );
}
