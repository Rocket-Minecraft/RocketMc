use std::sync::atomic::{AtomicI32, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use rand::RngExt;
use rocketmc_data::Block;
use rocketmc_data::BlockDirection;
use rocketmc_data::block_properties::SuspiciousSandLikeProperties;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::world::WorldEvent;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::tick::TickPriority;
use rocketmc_world::world::BlockFlags;

use crate::block::entities::BlockEntity;
use crate::entity::Entity;
use crate::entity::item::ItemEntity;
use crate::entity::player::Player;
use crate::world::World;

/// Vanilla `BrushableBlockEntity`: brush strokes needed to complete brushing.
const BRUSH_STROKES_TO_COMPLETE: i32 = 10;
/// Vanilla `BrushableBlockEntity`: ticks a stroke keeps the reset countdown
/// alive, and the stroke cooldown between two accepted strokes.
const BRUSH_RESET_HOLD_TICKS: i64 = 40;
const BRUSH_STROKE_COOLDOWN_TICKS: i64 = 10;

pub struct BrushableBlockBlockEntity {
    pub position: BlockPos,
    pub item: Mutex<Option<ItemStack>>,
    /// Vanilla `brushCount`: strokes applied so far; 10 completes the brush.
    brush_count: AtomicI32,
    /// Vanilla `brushCountResetsAtTick`: world age after which the decay in
    /// [`Self::check_reset`] resumes (refreshed by every stroke).
    brush_count_resets_at: AtomicI64,
    /// Vanilla `coolDownEndsAtTick`: world age before which strokes are ignored.
    cooldown_ends_at: AtomicI64,
    pub hit_direction: Mutex<Option<u8>>,
    pub loot_table: Mutex<Option<String>>,
    pub loot_table_seed: Mutex<i64>,
}

impl BlockEntity for BrushableBlockBlockEntity {
    fn resource_location(&self) -> &'static str {
        Self::ID
    }

    fn get_position(&self) -> BlockPos {
        self.position
    }

    fn from_nbt(nbt: &rocketmc_nbt::compound::NbtCompound, position: BlockPos) -> Self
    where
        Self: Sized,
    {
        let loot_table = nbt.get_string("LootTable").map(ToString::to_string);
        let loot_table_seed = nbt.get_long("LootTableSeed").unwrap_or(0);
        // Vanilla `loadAdditional`: a present loot table takes precedence and
        // the item is emptied — the loot is generated on the first stroke.
        let item = if loot_table.is_some() {
            None
        } else {
            nbt.get_compound("item")
                .and_then(ItemStack::read_item_stack)
        };
        let hit_direction = nbt
            .get_byte("hit_direction")
            .or_else(|| nbt.get_byte("direction"))
            .map(|b| b as u8);
        // Vanilla `BrushableBlockEntity.loadAdditional` restores neither the
        // brush progress nor the cooldowns, so partially brushed blocks start
        // over after a reload (only the DUSTED block state survives).
        Self {
            position,
            item: Mutex::new(item),
            brush_count: AtomicI32::new(0),
            brush_count_resets_at: AtomicI64::new(0),
            cooldown_ends_at: AtomicI64::new(0),
            hit_direction: Mutex::new(hit_direction),
            loot_table: Mutex::new(loot_table),
            loot_table_seed: Mutex::new(loot_table_seed),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        // Vanilla `saveAdditional` persists the loot table (or the already
        // unpacked item) only.
        if let Ok(loot_table) = self.loot_table.lock()
            && let Some(table) = loot_table.as_ref()
        {
            nbt.put_string("LootTable", table.clone());
            if let Ok(seed) = self.loot_table_seed.lock()
                && *seed != 0
            {
                nbt.put_long("LootTableSeed", *seed);
            }
        } else if let Ok(item) = self.item.lock()
            && let Some(it) = item.as_ref()
        {
            let mut it_nbt = NbtCompound::new();
            it.write_item_stack(&mut it_nbt);
            nbt.put_compound("item", it_nbt);
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        if let Ok(item) = self.item.try_lock()
            && let Some(ref it) = *item
        {
            let mut it_nbt = NbtCompound::new();
            it.write_item_stack(&mut it_nbt);
            nbt.put_compound("item", it_nbt);
        }
        if let Ok(direction) = self.hit_direction.try_lock()
            && let Some(dir) = *direction
        {
            nbt.put_byte("hit_direction", dir as i8);
        }
        Some(nbt)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl BrushableBlockBlockEntity {
    pub const ID: &'static str = "minecraft:brushable_block";

    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            item: Mutex::new(None),
            brush_count: AtomicI32::new(0),
            brush_count_resets_at: AtomicI64::new(0),
            cooldown_ends_at: AtomicI64::new(0),
            hit_direction: Mutex::new(None),
            loot_table: Mutex::new(None),
            loot_table_seed: Mutex::new(0),
        }
    }

    /// Vanilla `BrushableBlockEntity.brush`: one brush stroke, called every
    /// `ANIMATION_DURATION`/2 ticks while the player keeps using the brush.
    /// Returns `true` when the brushing completed (the caller damages the
    /// brush once for the whole excavation).
    pub fn brush(
        &self,
        world: &Arc<World>,
        player: Option<&Player>,
        direction: BlockDirection,
    ) -> bool {
        let game_time = world.get_world_age();
        {
            let mut hit_direction = self
                .hit_direction
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if hit_direction.is_none() {
                *hit_direction = Some(direction.to_index());
            }
        }
        self.brush_count_resets_at
            .store(game_time + BRUSH_RESET_HOLD_TICKS, Ordering::Relaxed);
        if game_time < self.cooldown_ends_at.load(Ordering::Relaxed) {
            return false;
        }
        self.cooldown_ends_at
            .store(game_time + BRUSH_STROKE_COOLDOWN_TICKS, Ordering::Relaxed);
        self.unpack_loot_table(world, player);

        let previous_state = self.completion_state();
        let strokes = self.brush_count.fetch_add(1, Ordering::Relaxed) + 1;
        if strokes >= BRUSH_STROKES_TO_COMPLETE {
            self.brushing_completed(world, player);
            return true;
        }
        self.schedule_reset(world);
        let completion_state = self.completion_state();
        if previous_state != completion_state {
            Self::set_dusted(world, &self.position, completion_state);
        }
        false
    }

    /// Vanilla `BrushableBlockEntity.checkReset`, run from the block's
    /// scheduled tick: without fresh strokes the progress decays by 2 every 4
    /// ticks and the DUSTED state follows it back down.
    pub fn check_reset(&self, world: &Arc<World>) {
        let game_time = world.get_world_age();
        if self.brush_count.load(Ordering::Relaxed) != 0
            && game_time >= self.brush_count_resets_at.load(Ordering::Relaxed)
        {
            let previous_state = self.completion_state();
            self.brush_count.store(
                (self.brush_count.load(Ordering::Relaxed) - 2).max(0),
                Ordering::Relaxed,
            );
            let completion_state = self.completion_state();
            if previous_state != completion_state {
                Self::set_dusted(world, &self.position, completion_state);
            }
            self.brush_count_resets_at
                .store(game_time + 4, Ordering::Relaxed);
        }

        if self.brush_count.load(Ordering::Relaxed) == 0 {
            *self
                .hit_direction
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
            self.brush_count_resets_at.store(0, Ordering::Relaxed);
            self.cooldown_ends_at.store(0, Ordering::Relaxed);
        } else {
            self.schedule_reset(world);
        }
    }

    /// Vanilla `getCompletionState`: 0 strokes -> 0, 1-2 -> 1, 3-5 -> 2, 6+ -> 3.
    fn completion_state(&self) -> u8 {
        let strokes = self.brush_count.load(Ordering::Relaxed);
        if strokes == 0 {
            0
        } else if strokes < 3 {
            1
        } else if strokes < 6 {
            2
        } else {
            3
        }
    }

    fn schedule_reset(&self, world: &Arc<World>) {
        let block = world.get_block(&self.position);
        world.schedule_block_tick(block, self.position, 2, TickPriority::Normal);
    }

    fn set_dusted(world: &Arc<World>, pos: &BlockPos, dusted: u8) {
        let state = world.get_block_state(pos);
        let block = Block::from_state_id(state.id);
        let mut props = SuspiciousSandLikeProperties::from_state_id(state.id);
        props.dusted = dusted;
        world.set_block_state(pos, props.to_state_id(block), BlockFlags::NOTIFY_ALL);
    }

    fn brushing_completed(&self, world: &Arc<World>, player: Option<&Player>) {
        self.drop_content(world, player);
        let state_id = world.get_block_state_id(&self.position);
        world.sync_world_event(
            WorldEvent::ParticlesAndSoundBrushBlockComplete,
            self.position,
            i32::from(state_id.as_u16()),
        );
        let turns_into = if world.get_block(&self.position) == &Block::SUSPICIOUS_GRAVEL {
            &Block::GRAVEL
        } else {
            &Block::SAND
        };
        world.set_block_state(
            &self.position,
            turns_into.default_state.id,
            BlockFlags::NOTIFY_ALL,
        );
    }

    fn drop_content(&self, world: &Arc<World>, player: Option<&Player>) {
        self.unpack_loot_table(world, player);
        let Some(mut stack) = self
            .item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .filter(|stack| !stack.is_empty())
        else {
            return;
        };
        // Vanilla drops the item at the face-adjacent position, biased by the
        // item entity's own size.
        let drop_direction = self
            .hit_direction
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .and_then(BlockDirection::from_index)
            .unwrap_or(BlockDirection::Up);
        let drop_pos = self.position.offset(drop_direction.to_offset());
        let center_range = 1.0 - f64::from(EntityType::ITEM.width());
        let half_size = f64::from(EntityType::ITEM.width()) / 2.0;
        let x = f64::from(drop_pos.0.x) + 0.5 * center_range + half_size;
        let y = f64::from(drop_pos.0.y) + 0.5 + f64::from(EntityType::ITEM.height()) / 2.0;
        let z = f64::from(drop_pos.0.z) + 0.5 * center_range + half_size;
        // Vanilla `this.item.split(random.nextInt(21) + 10)`.
        let dropped = stack.split((rand::rng().random_range(0..21) + 10) as u8);
        let item_entity = ItemEntity::new(
            Entity::new(world.clone(), Vector3::new(x, y, z), &EntityType::ITEM),
            dropped,
        );
        item_entity
            .get_entity()
            .set_velocity(Vector3::new(0.0, 0.0, 0.0));
        world.spawn_entity(Arc::new(item_entity));
    }

    /// Vanilla `unpackLootTable`: generate the archaeology loot once, on the
    /// first stroke, and keep it in `item` until the brushing completes.
    fn unpack_loot_table(&self, world: &World, player: Option<&Player>) {
        let Some(loot_key) = self
            .loot_table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        else {
            return;
        };
        if let Some(player) = player {
            player.trigger_advancement(
                crate::entity::player::advancement::trigger::AdvancementTrigger::PlayerGeneratesContainerLoot {
                    loot_table_id: loot_key.clone(),
                },
            );
        }
        let seed = *self
            .loot_table_seed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let actual_seed = if seed == 0 { rand::random() } else { seed };
        let stripped = loot_key.strip_prefix("minecraft:").unwrap_or(&loot_key);
        if let Some(table) = world
            .get_loot_table(&loot_key)
            .or_else(|| world.get_loot_table(stripped))
        {
            let items = table.generate_loot_with_context(
                actual_seed,
                &crate::world::loot::LootContextParameters {
                    world: Some(world),
                    ..Default::default()
                },
            );
            *self
                .item
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = items.into_iter().next();
        }
    }
}
