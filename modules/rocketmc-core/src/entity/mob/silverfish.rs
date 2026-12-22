use rand::RngExt;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Weak};

use uuid::Uuid;

use rocketmc_data::BlockState;
use rocketmc_data::entity::EntityType;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::Sound;
use rocketmc_data::{Block, BlockId};
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::world::BlockFlags;

use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::r#type::from_type;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        melee_attack::MeleeAttackGoal, revenge::RevengeGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    mob::{Mob, MobEntity},
};

const SILVERFISH_HUNTS: &[Hunt] = &[Hunt::new(2, TargetMatch::Type(&EntityType::PLAYER), true)];

/// Vanilla `SilverfishWakeUpFriendsGoal` search box: the hurt silverfish
/// releases silverfish hiding in infested blocks within this box.
const WAKE_UP_RANGE: (i32, i32) = (10, 5);
/// Vanilla `WakeUpFriendsGoal` samples 1000 positions in this volume.
const WAKE_UP_RANDOM_SAMPLES: usize = 1000;

pub struct SilverfishEntity {
    pub entity: Arc<MobEntity>,
    wake_up_friends_ticks: AtomicI32,
}

impl SilverfishEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let entity = Arc::new(MobEntity::new(entity));
        let silverfish = Self {
            entity,
            wake_up_friends_ticks: AtomicI32::new(0),
        };
        let mob_arc = Arc::new(silverfish);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.entity.goals_selector;
            let target_selector = &mob_arc.entity.target_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(4, Box::new(MeleeAttackGoal::new(1.0, false)));
            goal_selector.add_goal(5, Box::new(SilverfishMergeWithStoneGoal));
            goal_selector.add_goal(6, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                8,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(8, Box::new(RandomLookAroundGoal::default()));

            target_selector.add_goal(1, Box::new(RevengeGoal::new(true).alerting_others()));
            hunting::apply(target_selector, &mob_arc.entity, SILVERFISH_HUNTS);
        };

        mob_arc
    }

    /// Vanilla `SilverfishWakeUpFriendsGoal`: every infested stone-type block
    /// in the search box breaks and releases the silverfish hiding in it.
    fn wake_up_friends(&self) {
        let entity = &self.entity.living_entity.entity;
        let world = entity.world.load();
        let center = entity.block_pos.load();
        let (h, v) = WAKE_UP_RANGE;

        let mut rng = rand::rng();
        for _ in 0..WAKE_UP_RANDOM_SAMPLES {
            let dx = rng.random_range(-h..=h);
            let dy = rng.random_range(-v..=v);
            let dz = rng.random_range(-h..=h);
            let pos = BlockPos::new(center.0.x + dx, center.0.y + dy, center.0.z + dz);
            if !is_infested_block(world.get_block_and_state(&pos).0) {
                continue;
            }
            // Vanilla `ServerLevel.destroyBlock(pos, false, silverfish)`:
            // no block drops; the fish hidden in the block is released.
            world.set_block_state(&pos, Block::AIR.default_state.id, BlockFlags::NOTIFY_ALL);
            let spawn_pos = Vector3::new(
                f64::from(pos.0.x) + 0.5,
                f64::from(pos.0.y),
                f64::from(pos.0.z) + 0.5,
            );
            world.spawn_particle(
                spawn_pos,
                Vector3::new(0.0, 0.0, 0.0),
                0.15,
                2,
                Particle::Poof,
            );
            let silverfish = from_type(&EntityType::SILVERFISH, spawn_pos, &world, Uuid::new_v4());
            world.spawn_entity(silverfish);
        }
    }

    /// Vanilla `SilverfishMergeWithStoneGoal`: a hurt silverfish escapes into
    /// an adjacent stone-type block, which turns into its infested variant.
    fn try_merge_with_stone(&self) -> bool {
        let entity = &self.entity.living_entity.entity;
        let world = entity.world.load();
        if !world.level_info.load().game_rules.mob_griefing {
            return false;
        }
        let center = entity.block_pos.load();

        for (dx, dy, dz) in [
            (1, 0, 0),
            (-1, 0, 0),
            (0, 1, 0),
            (0, -1, 0),
            (0, 0, 1),
            (0, 0, -1),
        ] {
            let pos = BlockPos::new(center.0.x + dx, center.0.y + dy, center.0.z + dz);
            let Some(infested) = infested_counterpart(world.get_block_and_state(&pos).0) else {
                continue;
            };
            world.set_block_state(&pos, infested.default_state.id, BlockFlags::NOTIFY_ALL);
            let hide_pos = Vector3::new(
                f64::from(pos.0.x) + 0.5,
                f64::from(pos.0.y),
                f64::from(pos.0.z) + 0.5,
            );
            world.spawn_particle(
                hide_pos,
                Vector3::new(0.0, 0.0, 0.0),
                0.15,
                2,
                Particle::Poof,
            );
            entity.remove();
            return true;
        }
        false
    }
}

/// Vanilla `SilverfishMergeWithStoneGoal`: an idle silverfish occasionally
/// hides in an adjacent stone-type block. The block conversion is performed
/// only when this movement/merge goal is selected, never as a 50% side effect
/// of taking damage.
struct SilverfishMergeWithStoneGoal;

impl crate::entity::ai::goal::Goal for SilverfishMergeWithStoneGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        mob.get_mob_entity().get_target().is_none() && mob.get_random().random_range(0..10) == 0
    }

    fn start(&mut self, mob: &dyn Mob) {
        if let Some(silverfish) = mob
            .get_entity()
            .cast_any()
            .downcast_ref::<SilverfishEntity>()
        {
            silverfish.try_merge_with_stone();
        }
    }

    fn controls(&self) -> crate::entity::ai::goal::Controls {
        crate::entity::ai::goal::Controls::MOVE
    }
}

/// Whether the block hides a silverfish (vanilla `InfestedBlock`).
const fn is_infested_block(block: &Block) -> bool {
    matches!(
        block.id,
        BlockId::INFESTED_STONE
            | BlockId::INFESTED_COBBLESTONE
            | BlockId::INFESTED_STONE_BRICKS
            | BlockId::INFESTED_MOSSY_STONE_BRICKS
            | BlockId::INFESTED_CRACKED_STONE_BRICKS
            | BlockId::INFESTED_CHISELED_STONE_BRICKS
            | BlockId::INFESTED_DEEPSLATE
    )
}

/// Vanilla's infested-block counterpart table (`InfestedBlockEvent`).
const fn infested_counterpart(block: &Block) -> Option<&'static Block> {
    Some(match block.id {
        BlockId::STONE => &Block::INFESTED_STONE,
        BlockId::COBBLESTONE => &Block::INFESTED_COBBLESTONE,
        BlockId::STONE_BRICKS => &Block::INFESTED_STONE_BRICKS,
        BlockId::MOSSY_STONE_BRICKS => &Block::INFESTED_MOSSY_STONE_BRICKS,
        BlockId::CRACKED_STONE_BRICKS => &Block::INFESTED_CRACKED_STONE_BRICKS,
        BlockId::CHISELED_STONE_BRICKS => &Block::INFESTED_CHISELED_STONE_BRICKS,
        BlockId::DEEPSLATE => &Block::INFESTED_DEEPSLATE,
        _ => return None,
    })
}

impl Mob for SilverfishEntity {
    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntitySilverfishStep, 0.15, 1.0);
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.entity
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let entity = &self.entity.living_entity.entity;
        if !entity.is_alive() {
            return;
        }

        let yaw = entity.yaw.load();
        entity.body_yaw.store(yaw);
        entity.head_yaw.store(yaw);
    }

    fn custom_server_ai_step(&self, _caller: &dyn EntityBase) {
        let ticks = self.wake_up_friends_ticks.load(Ordering::Relaxed);
        if ticks > 0 {
            let remaining = self.wake_up_friends_ticks.fetch_sub(1, Ordering::Relaxed);
            if remaining == 1 {
                self.wake_up_friends();
            }
        }
    }

    fn on_damage(
        &self,
        _damage_type: rocketmc_data::damage::DamageType,
        _source: Option<&dyn EntityBase>,
    ) {
        // Any successful hit wakes the nearby silverfish; vanilla does not
        // restrict this to player-attributed damage or poison ticks.
        if self.wake_up_friends_ticks.load(Ordering::Relaxed) == 0 {
            self.wake_up_friends_ticks.store(20, Ordering::Relaxed);
        }
    }
}
