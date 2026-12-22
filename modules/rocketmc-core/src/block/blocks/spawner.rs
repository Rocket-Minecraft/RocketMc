use std::sync::Arc;

use crate::block::entities::mob_spawner::MobSpawnerBlockEntity;
use crate::entity::experience_orb::ExperienceOrbEntity;
use rocketmc_data::Block;
use rocketmc_macros::rocketmc_block;
use rocketmc_util::GameMode;

use crate::block::{BlockBehaviour, BrokenArgs, OnSyncedBlockEventArgs, PlacedArgs};

#[rocketmc_block("minecraft:spawner")]
pub struct SpawnerBlock;

impl BlockBehaviour for SpawnerBlock {
    fn on_synced_block_event(&self, _args: OnSyncedBlockEventArgs<'_>) -> bool {
        true
    }

    fn placed(&self, args: PlacedArgs<'_>) {
        {
            let spawner_block_entity = MobSpawnerBlockEntity::new(*args.position, None);
            args.world.add_block_entity(Arc::new(spawner_block_entity));
        }
    }

    fn broken(&self, args: BrokenArgs<'_>) {
        // Vanilla `SpawnerBlock.spawnAfterBreak` only pops the 15-43 XP when
        // the break reaches `playerDestroy`, which `ServerPlayerGameMode`
        // gates on `player.hasCorrectToolForDrops(state)` — a pickaxe for a
        // spawner. Silk Touch is not required (spawners never drop as an
        // item in Java Edition).
        if args.player.gamemode.load() != GameMode::Creative
            && args
                .player
                .can_harvest(args.state, Block::from_state_id(args.state.id))
            && args.world.level_info.load().game_rules.block_drops
        {
            let xp_count = 15 + rand::random_range(0..15) + rand::random_range(0..15);
            ExperienceOrbEntity::spawn(args.world, args.position.to_centered_f64(), xp_count);
        }
    }
}
