use rocketmc_data::{
    Block, BlockDirection, BlockState, BlockStateId, Enchantment,
    block_properties::CampfireLikeProperties,
    damage::DamageType,
    data_component_impl::EquipmentSlot,
    effect::StatusEffect,
    fluid::Fluid,
    recipes::{CookingRecipeKind, get_cooking_recipe_with_ingredient},
};
use rocketmc_macros::rocketmc_block_from_tag;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::tick::TickPriority;

use crate::block::entities::campfire::CampfireBlockEntity;
use crate::{
    block::{
        BlockBehaviour, BlockIsReplacing, GetStateForNeighborUpdateArgs, OnEntityCollisionArgs,
        OnPlaceArgs, OnProjectileHitArgs, PathComputationType, PlacedArgs, UseWithItemArgs,
        registry::BlockActionResult,
    },
    entity::EntityBase,
};
use rocketmc_world::world::BlockFlags;
use std::sync::Arc;

#[rocketmc_block_from_tag("minecraft:campfires")]
pub struct CampfireBlock;

impl CampfireBlock {
    /// Vanilla `CampfireBlock.isLitCampfire`.
    fn is_lit_campfire(world: &crate::world::World, pos: &BlockPos) -> bool {
        use rocketmc_data::tag::{self, Taggable};
        let (block, state) = world.get_block_and_state(pos);
        block.has_tag(&tag::Block::MINECRAFT_CAMPFIRES)
            && CampfireLikeProperties::from_state_id(state.id).lit
    }

    /// Vanilla `CampfireBlock.isSmokeyPos`: looks straight down up to five
    /// blocks for a lit campfire. A block whose collision shape touches the
    /// centre 4x4 column (hay bale, solid block, ...) stops the smoke, except
    /// that a lit campfire directly under that block still counts.
    #[must_use]
    pub fn is_smokey_pos(world: &crate::world::World, pos: &BlockPos) -> bool {
        const COLUMN_MIN: f64 = 6.0 / 16.0;
        const COLUMN_MAX: f64 = 10.0 / 16.0;
        for i in 1..=5 {
            let below = BlockPos::new(pos.0.x, pos.0.y - i, pos.0.z);
            if Self::is_lit_campfire(world, &below) {
                return true;
            }
            let (_, state) = world.get_block_and_state(&below);
            let blocks_smoke = state.get_block_collision_shapes().any(|shape| {
                shape.min.x.max(COLUMN_MIN) < shape.max.x.min(COLUMN_MAX)
                    && shape.min.z.max(COLUMN_MIN) < shape.max.z.min(COLUMN_MAX)
                    && shape.min.y.max(0.0) < shape.max.y.min(1.0)
            });
            if blocks_smoke {
                let under = BlockPos::new(below.0.x, below.0.y - 1, below.0.z);
                return Self::is_lit_campfire(world, &under);
            }
        }
        false
    }
}

impl BlockBehaviour for CampfireBlock {
    fn placed(&self, args: PlacedArgs<'_>) {
        let entity = CampfireBlockEntity::new(*args.position);
        args.world.add_block_entity(Arc::new(entity));
    }

    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        let state = args.world.get_block_state(args.position);
        if !CampfireLikeProperties::from_state_id(state.id).lit {
            return BlockActionResult::PassToDefaultBlockAction;
        }

        let Some(recipe) = get_cooking_recipe_with_ingredient(
            args.item_stack.item,
            CookingRecipeKind::CampfireCooking,
        ) else {
            return BlockActionResult::PassToDefaultBlockAction;
        };

        let Some(block_entity) = args.world.get_block_entity(args.position) else {
            return BlockActionResult::PassToDefaultBlockAction;
        };
        let Some(campfire) = block_entity.as_any().downcast_ref::<CampfireBlockEntity>() else {
            return BlockActionResult::PassToDefaultBlockAction;
        };

        for slot in 0..CampfireBlockEntity::SLOT_COUNT {
            let mut stored = campfire.items[slot]
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !stored.is_empty() {
                continue;
            }

            *stored = args
                .item_stack
                .split_unless_creative(args.player.gamemode.load(), 1);
            *campfire.cooking_times[slot]
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = 0;
            *campfire.cooking_total_times[slot]
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = recipe.cookingtime;
            drop(stored);

            args.player.increment_stat(
                rocketmc_data::statistic::StatisticCategory::Custom,
                rocketmc_data::statistic::CustomStatistic::InteractWithCampfire as i32,
                1,
            );
            args.world.update_block_entity(&block_entity);
            return BlockActionResult::Success;
        }

        BlockActionResult::PassToDefaultBlockAction
    }

    fn on_entity_collision(&self, args: OnEntityCollisionArgs<'_>) {
        if CampfireLikeProperties::from_state_id(args.state.id).lit
            && let Some(living_entity) = args.entity.get_living_entity()
        {
            let has_frost_walker_enchantment = {
                let equipment = living_entity
                    .entity_equipment
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                equipment
                    .equipment
                    .get(&EquipmentSlot::FEET)
                    .is_some_and(|boots| {
                        boots.get_enchantment_level(&Enchantment::FROST_WALKER) != 0
                    })
            };
            let has_fire_res = living_entity
                .get_effect(&StatusEffect::FIRE_RESISTANCE)
                .is_some();
            if has_frost_walker_enchantment || has_fire_res {
                // Campfire damage is prevented by Frost Walker boots or fire resistance.
                return;
            }
            let damage_amount = if args.block == &Block::SOUL_CAMPFIRE {
                2.0
            } else {
                1.0
            };
            args.entity
                .damage(args.entity, damage_amount, DamageType::CAMPFIRE);
        }
    }

    fn on_projectile_hit(&self, args: OnProjectileHitArgs<'_>) {
        let props = CampfireLikeProperties::from_state_id(args.state.id);
        if !args.projectile.get_entity().is_on_fire() || props.lit || props.waterlogged {
            return;
        }

        let mut lit_props = props;
        lit_props.lit = true;
        args.world.set_block_state(
            args.position,
            lit_props.to_state_id(args.block),
            BlockFlags::NOTIFY_ALL,
        );
    }

    fn on_place(&self, args: OnPlaceArgs<'_>) -> BlockStateId {
        let is_replacing_water = matches!(args.replacing, BlockIsReplacing::Water(_));
        let mut props = CampfireLikeProperties::from_state_id(args.block.default_state.id);
        props.waterlogged = is_replacing_water;
        props.signal_fire = is_signal_fire_base_block(args.world.get_block(&args.position.down()));
        props.lit = !is_replacing_water;
        props.facing = args.player.get_entity().get_horizontal_facing();
        props.to_state_id(args.block)
    }

    fn get_state_for_neighbor_update(
        &self,
        args: GetStateForNeighborUpdateArgs<'_>,
    ) -> BlockStateId {
        let mut props = CampfireLikeProperties::from_state_id(args.state_id);
        if props.waterlogged {
            props.lit = false;
            args.world.schedule_fluid_tick(
                &Fluid::WATER,
                *args.position,
                Fluid::WATER.flow_speed as u16,
                TickPriority::Normal,
            );
        }

        if args.direction == BlockDirection::Down {
            props.signal_fire =
                is_signal_fire_base_block(args.world.get_block(args.neighbor_position));
        }

        props.to_state_id(args.block)
    }

    fn is_pathfindable(&self, _state: &BlockState, _computation_type: PathComputationType) -> bool {
        false
    }
}

fn is_signal_fire_base_block(block: &Block) -> bool {
    block == &Block::HAY_BLOCK
}
