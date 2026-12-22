use rocketmc_data::Block;
use rocketmc_data::BlockStateId;
use rocketmc_data::block_properties::TntLikeProperties;
use rocketmc_data::game_event::GameEvent;
use rocketmc_data::item::Item;
use rocketmc_data::sound::SoundCategory;
use rocketmc_data::translation;
use rocketmc_macros::rocketmc_block;
use rocketmc_util::GameMode;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::text::TextComponent;
use rocketmc_world::world::BlockFlags;
use std::sync::Arc;

use super::redstone::block_receives_redstone_power;
use crate::block::registry::BlockActionResult;
use crate::block::{
    BlockBehaviour, BrokenArgs, ExplodeArgs, OnNeighborUpdateArgs, OnProjectileHitArgs, PlacedArgs,
    UseWithItemArgs,
};
use crate::entity::EntityBase;
use crate::entity::tnt::TNTEntity;
use crate::world::World;

#[rocketmc_block("minecraft:tnt")]
pub struct TNTBlock;

impl TNTBlock {
    /// Vanilla `TntBlock.prime` plus the block removal its callers do.
    pub fn prime(world: &Arc<World>, location: &BlockPos) -> bool {
        Self::prime_with_owner(world, location, None)
    }

    /// [`Self::prime`], crediting the explosion to `owner`.
    pub fn prime_with_owner(
        world: &Arc<World>,
        location: &BlockPos,
        owner: Option<uuid::Uuid>,
    ) -> bool {
        if !world.level_info.load().game_rules.tnt_explodes {
            return false;
        }

        // Claim the block atomically: if another task replaced the TNT in the meantime, its
        // block stays untouched and only one caller ever ignites this TNT.
        let Some(tnt_state) = world.set_block_state_if(
            location,
            BlockStateId::AIR,
            BlockFlags::NOTIFY_ALL,
            |state| state.to_block() == &Block::TNT,
        ) else {
            return false;
        };

        if Self::spawn_primed_with_owner(world, location, owner) {
            return true;
        }

        // A plugin cancelled priming: put the TNT back unless something else took its place.
        // Skipping `placed` keeps powered TNT from re-priming itself in a loop.
        world.set_block_state_if(
            location,
            tnt_state,
            BlockFlags::NOTIFY_ALL | BlockFlags::SKIP_BLOCK_ADDED_CALLBACK,
            |state| state == BlockStateId::AIR,
        );
        false
    }

    /// Primes a TNT block the caller already took out of the world.
    pub fn spawn_primed(world: &Arc<World>, location: &BlockPos) -> bool {
        Self::spawn_primed_with_owner(world, location, None)
    }

    /// [`Self::spawn_primed`], crediting the explosion to `owner`.
    pub fn spawn_primed_with_owner(
        world: &Arc<World>,
        location: &BlockPos,
        owner: Option<uuid::Uuid>,
    ) -> bool {
        let Some(tnt) = Self::prepare(world, location) else {
            return false;
        };
        tnt.set_owner(owner);
        Self::ignite(world, location, tnt);
        true
    }

    /// Gamerule and plugin events; `None` when priming is denied.
    fn prepare(world: &Arc<World>, location: &BlockPos) -> Option<Arc<TNTEntity>> {
        if !world.level_info.load().game_rules.tnt_explodes {
            return None;
        }
        let mut event = crate::plugin::api::events::block::tnt_prime::TNTPrimeEvent::new(
            *location,
            "REDSTONE".to_string(),
        );
        if let Some(server) = world.server.upgrade() {
            server.plugin_manager.fire_blocking(&server, &mut event);
        }
        if event.cancelled {
            return None;
        }

        let tnt = TNTEntity::primed(world, location, TNTEntity::DEFAULT_FUSE);
        let mut prime_event =
            crate::plugin::api::events::entity::explosion_prime::ExplosionPrimeEvent::new(
                tnt.get_entity().entity_id,
                TNTEntity::DEFAULT_POWER,
                false,
            );
        if let Some(server) = world.server.upgrade() {
            server
                .plugin_manager
                .fire_blocking(&server, &mut prime_event);
        }
        if prime_event.cancelled {
            return None;
        }

        Some(tnt)
    }

    fn ignite(world: &Arc<World>, location: &BlockPos, tnt: Arc<TNTEntity>) {
        let pos = tnt.get_entity().pos.load();
        world.spawn_entity(tnt);
        world.play_sound(
            rocketmc_data::sound::Sound::EntityTntPrimed,
            SoundCategory::Blocks,
            &pos,
        );
        world.emit_game_event(GameEvent::PrimeFuse.name(), location.to_centered_f64());
    }
}

impl BlockBehaviour for TNTBlock {
    fn use_with_item(&self, args: UseWithItemArgs<'_>) -> BlockActionResult {
        let item_id = args.item_stack.item.id;
        if item_id != Item::FLINT_AND_STEEL.id && item_id != Item::FIRE_CHARGE.id {
            return BlockActionResult::PassToDefaultBlockAction;
        }

        if Self::prime_with_owner(
            args.world,
            args.position,
            Some(args.player.get_entity().entity_uuid),
        ) {
            if args.player.gamemode.load() != GameMode::Creative {
                if item_id == Item::FLINT_AND_STEEL.id {
                    let _ = args.item_stack.damage_item(1);
                } else {
                    args.item_stack.decrement(1);
                }
            }
            BlockActionResult::Success
        } else if !args.world.level_info.load().game_rules.tnt_explodes {
            args.player.send_system_message_raw(
                &TextComponent::translate(translation::java::BLOCK_MINECRAFT_TNT_DISABLED, []),
                true,
            );
            BlockActionResult::Pass
        } else {
            BlockActionResult::Success
        }
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        if args.block != Block::from_state_id(args.old_state_id)
            && block_receives_redstone_power(args.world, args.position)
        {
            Self::prime(args.world, args.position);
        }
    }

    fn on_neighbor_update(&self, args: OnNeighborUpdateArgs<'_>) {
        if block_receives_redstone_power(args.world, args.position) {
            Self::prime(args.world, args.position);
        }
    }

    fn broken(&self, args: BrokenArgs<'_>) {
        if args.player.gamemode.load() != GameMode::Creative {
            let props = TntLikeProperties::from_state_id(args.state.id);
            if props.r#unstable {
                // `break_block` already swapped the TNT away, so `prime` would find no TNT here.
                Self::spawn_primed_with_owner(
                    args.world,
                    args.position,
                    Some(args.player.get_entity().entity_uuid),
                );
            }
        }
    }

    fn on_projectile_hit(&self, args: OnProjectileHitArgs<'_>) {
        if args.projectile.get_entity().is_on_fire() {
            // Vanilla `TntBlock.onProjectileHit`: the shooter is credited.
            let owner = args
                .projectile
                .get_projectile_owner()
                .and_then(crate::entity::projectile::owner::ProjectileOwner::owner_uuid);
            Self::prime_with_owner(args.world, args.position, owner);
        }
    }

    fn explode(&self, args: ExplodeArgs<'_>) {
        // Vanilla `TntBlock.wasExploded`: gated on `GameRules.TNT_EXPLODES`, no sound.
        if !args.world.level_info.load().game_rules.tnt_explodes {
            return;
        }
        let fuse = TNTEntity::random_short_fuse(TNTEntity::DEFAULT_FUSE);
        let tnt = TNTEntity::primed(args.world, args.position, fuse);
        // Vanilla `TntBlock.wasExploded`: TNT set off by an explosion keeps its cause.
        tnt.set_owner(args.owner);
        args.world.spawn_entity(tnt);
    }

    fn should_drop_items_on_explosion(&self) -> bool {
        false
    }
}
