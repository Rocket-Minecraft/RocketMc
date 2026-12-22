use crossbeam::atomic::AtomicCell;
use rocketmc_data::Block;
use rocketmc_data::BlockState;
use rocketmc_data::BlockStateId;
use rocketmc_data::damage::DamageType;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_protocol::bedrock::client::CUpdateBlock;
use rocketmc_protocol::java::client::play::CBlockUpdate;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::world::BlockFlags;
use std::sync::{Arc, atomic::Ordering};

use crate::{
    block::{
        blocks::{anvil::AnvilBlock, falling::FallingBlock},
        registry::can_replace_with_other_block,
    },
    entity::{Entity, EntityBase, living::LivingEntity},
    server::Server,
    world::World,
};

/// What landing did to a falling anvil (vanilla `FallingBlockEntity.causeFallDamage`).
enum AnvilLanding {
    Unchanged,
    /// Anvil became chipped / damaged.
    Damaged(BlockStateId),
    /// A damaged anvil broke: no block is placed and no item drops.
    Broken,
}

pub struct FallingEntity {
    entity: Entity,
    block_state_id: BlockStateId,
    /// Accumulated fall distance in blocks, used for the vanilla anvil
    /// landing damage (`FallingBlockEntity.causeFallDamage`).
    fall_distance: AtomicCell<f32>,
}

impl FallingEntity {
    pub const fn new(mut entity: Entity, block_state_id: BlockStateId) -> Self {
        entity.blocks_building = true;
        Self {
            entity,
            block_state_id,
            fall_distance: AtomicCell::new(0.0),
        }
    }

    /// Replaced the current Block and Spawns a new Falling one (synchronous)
    pub fn replace_spawn(world: &Arc<World>, position: BlockPos, block_state: BlockStateId) {
        // Replace the original block with its fluid state (vanilla `FallingBlockEntity.fall`): a
        // waterlogged block leaves a water source behind instead of air.
        let (original_block, original_state) = world.get_block_and_state(&position);
        let replacement = if original_block.is_waterlogged(original_state.id) {
            Block::WATER.default_state.id
        } else {
            Block::AIR.default_state.id
        };
        world.set_block_state(&position, replacement, BlockFlags::NOTIFY_ALL);

        let position = position.0.to_f64().add_raw(0.5, 0.0, 0.5);
        let entity = Entity::new(world.clone(), position, &EntityType::FALLING_BLOCK);
        entity
            .data
            .store(i32::from(block_state.as_u16()), Ordering::Relaxed);
        let entity = Arc::new(Self::new(entity, block_state));
        world.spawn_entity_non_save(entity);
    }

    /// Vanilla `FallingBlockEntity.causeFallDamage` for anvils: with
    /// `i = ceil(fallDistance - 1)` (no damage when negative), every living,
    /// alive entity inside the falling block's bounding box takes
    /// `min(floor(i * 2), 40)` damage (the first block of the drop is free,
    /// a 21+ block drop caps out). Creative and spectator players are never hit.
    fn hurt_entities_on_landing(&self, block: &Block) -> AnvilLanding {
        if !block.has_tag(&tag::Block::MINECRAFT_ANVIL) {
            return AnvilLanding::Unchanged;
        }

        let steps = (self.fall_distance.load() - 1.0).ceil();
        if steps < 0.0 {
            return AnvilLanding::Unchanged;
        }

        // Vanilla anvil: `fallDamagePerDistance = 2.0`, `fallDamageMax = 40`.
        let damage = (steps * 2.0).floor().min(40.0);
        if damage <= 0.0 {
            return AnvilLanding::Unchanged;
        }

        let world = self.entity.world.load();
        let bounding_box = self.entity.bounding_box.load();
        let own_entity_id = self.entity.entity_id;
        let mut targets: Vec<Arc<dyn EntityBase>> = Vec::new();
        world.extend_entities_in_box_where(&mut targets, usize::MAX, bounding_box, |target| {
            let target_entity = target.get_entity();
            target_entity.entity_id != own_entity_id
                && target.get_living_entity().is_some()
                && target_entity.is_alive()
                && !target.is_spectator()
                && target
                    .get_player()
                    .is_none_or(|player| !player.is_creative())
        });

        for target in targets {
            // `caller` is the entity being hurt (see `EntityBase::damage`, which
            // damages its `caller`): passing the falling block here hurt the
            // block itself, so anvils never damaged anything. The falling block is
            // the direct source, like vanilla's `damageSources().fallingAnvil(this)`.
            target.damage_with_context(
                target.as_ref(),
                damage,
                DamageType::FALLING_ANVIL,
                None,
                Some(self),
                None,
            );
        }

        // Vanilla: `f > 0 && random.nextFloat() < 0.05 + i * 0.05` damages the anvil
        // (anvil -> chipped -> damaged -> broken), whether or not anything was hit.
        if rand::random::<f32>() < 0.05 + steps * 0.05 {
            return match AnvilBlock::damage(self.block_state_id) {
                Some(damaged) => AnvilLanding::Damaged(damaged),
                None => AnvilLanding::Broken,
            };
        }
        AnvilLanding::Unchanged
    }
}

impl EntityBase for FallingEntity {
    fn tick(&self, caller: &dyn EntityBase, _server: &Server) {
        let entity = &self.entity;
        let mut velo = entity.velocity.load();
        velo.y -= self.get_gravity();

        entity.velocity.store(velo);

        // Vanilla accumulates the *actual* distance dropped by each move (used by
        // anvils to compute landing damage), not the requested velocity, so the
        // last tick of a fall only counts the part before the block hit the ground.
        let start_y = entity.pos.load().y;
        entity.move_entity(caller, velo);
        let dropped = start_y - entity.pos.load().y;
        if dropped > 0.0 {
            self.fall_distance
                .store(self.fall_distance.load() + dropped as f32);
        }
        entity.tick_block_collisions(caller);
        if entity.on_ground.load(Ordering::Relaxed) {
            entity.velocity.store(velo.multiply(0.7, -0.5, 0.7));
            let world = entity.world.load();
            let landing_pos = self.entity.block_pos.load();
            let (current_block, current_state) = world.get_block_and_state(&landing_pos);
            // Vanilla waits until a piston has finished moving a block through the landing cell.
            if current_block != &Block::MOVING_PISTON {
                let mut state_id = self.block_state_id;
                let block = Block::from_state_id(state_id);
                // Vanilla `causeFallDamage` runs during the move that lands the
                // entity, before the block is placed or dropped.
                let landing = self.hurt_entities_on_landing(block);
                let broken_anvil = matches!(landing, AnvilLanding::Broken);
                if let AnvilLanding::Damaged(damaged) = landing {
                    state_id = damaged;
                }
                let block = Block::from_state_id(state_id);
                let (below_block, below_state) = world.get_block_and_state(&landing_pos.down());
                let may_replace = can_replace_with_other_block(current_block, current_state);
                let would_continue_falling =
                    FallingBlock::can_fall_through(below_state, below_block);
                let would_survive = world.block_registry.can_place_at(
                    None,
                    Some(&**world),
                    &**world,
                    None,
                    block,
                    state_id.to_state(),
                    &landing_pos,
                    None,
                    None,
                ) && !would_continue_falling;
                if broken_anvil {
                    // Vanilla `cancelDrop`: the anvil is destroyed, no block, no drop.
                    if !entity.is_silent() {
                        world.sync_world_event(
                            rocketmc_data::world::WorldEvent::SoundAnvilBroken,
                            landing_pos,
                            0,
                        );
                    }
                } else if may_replace && would_survive {
                    if block.has_tag(&tag::Block::MINECRAFT_CONCRETE_POWDERS)
                        && FallingBlock::should_solidify(&**world, &landing_pos)
                        && let Some(name) = block.name.strip_suffix("_powder")
                        && let Some(concrete) = Block::from_name(name)
                    {
                        state_id = concrete.default_state.id;
                    }
                    world.set_block_state(&landing_pos, state_id, BlockFlags::NOTIFY_ALL);
                    // Vanilla `onLand` of anvils and pointed dripstone (silent entities stay quiet).
                    if !entity.is_silent() {
                        let land_event = if block.has_tag(&tag::Block::MINECRAFT_ANVIL) {
                            Some(rocketmc_data::world::WorldEvent::SoundAnvilLand)
                        } else if block == &Block::POINTED_DRIPSTONE {
                            Some(rocketmc_data::world::WorldEvent::SoundPointedDripstoneLand)
                        } else {
                            None
                        };
                        if let Some(event) = land_event {
                            world.sync_world_event(event, landing_pos, 0);
                        }
                    }
                    // block updates to watchers before the despawn, else a invisible block gap until the tick flush.
                    let placed = world.get_block_state_id(&landing_pos);
                    world.send_to_tracking_players_editioned(
                        entity,
                        &CBlockUpdate::new(landing_pos, i32::from(placed.as_u16()).into()),
                        &CUpdateBlock::new(landing_pos, BlockState::to_be_network_id(placed)),
                    );
                } else {
                    // Vanilla `onBrokenAfterFall`: an anvil that cannot settle breaks loudly.
                    if !entity.is_silent() && block.has_tag(&tag::Block::MINECRAFT_ANVIL) {
                        world.sync_world_event(
                            rocketmc_data::world::WorldEvent::SoundAnvilBroken,
                            landing_pos,
                            0,
                        );
                    }
                    if world.level_info.load().game_rules.entity_drops
                        && let Some(item) = Item::from_id(block.item_id)
                    {
                        entity.spawn_at_location(ItemStack::new(1, item));
                    }
                }
                self.entity.remove();
            }
        }

        entity.velocity.store(velo.multiply(0.98, 0.98, 0.98));
    }

    fn init_data_tracker(&self) {
        self.entity.set_synced_data(
            rocketmc_data::tracked_data::falling_block::START_POS,
            self.entity.block_pos.load(),
        );
    }

    fn get_entity(&self) -> &Entity {
        &self.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        None
    }
    fn damage(&self, _caller: &dyn EntityBase, _amount: f32, _damage_type: DamageType) -> bool {
        false
    }

    fn get_gravity(&self) -> f64 {
        0.04
    }

    fn entity_bedrock_spawn_metadata(
        &self,
    ) -> Option<rocketmc_protocol::bedrock::client::set_actor_data::SyncedActorDataList> {
        let mut meta =
            rocketmc_protocol::bedrock::client::set_actor_data::SyncedActorDataList::new();
        let runtime_id = BlockState::to_be_network_id(self.block_state_id);
        meta.set(
            rocketmc_protocol::bedrock::client::set_actor_data::entity_data_key::VARIANT,
            rocketmc_protocol::bedrock::client::set_actor_data::MetadataValue::Int(
                runtime_id as i32,
            ),
        );
        Some(meta)
    }

    fn bedrock_y_offset(&self) -> f64 {
        0.49
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }
}
