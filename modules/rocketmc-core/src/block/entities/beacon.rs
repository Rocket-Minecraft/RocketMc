use rocketmc_data::data_component_impl::IDSetContent;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::Taggable;
use std::any::Any;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use rocketmc_data::Block;
use rocketmc_data::effect::StatusEffect;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::boundingbox::BoundingBox;
use rocketmc_util::math::position::BlockPos;

use crate::block::entities::BlockEntity;
use crate::world::World;
use rocketmc_inventory::{Clearable, Inventory, PropertyDelegate};

pub struct BeaconBlockEntity {
    pub position: BlockPos,
    pub primary_effect: AtomicI32,
    pub secondary_effect: AtomicI32,
    pub levels: AtomicI32,
    pub dirty: AtomicBool,
    pub payment: Arc<Mutex<ItemStack>>,

    // Vanilla Parity Fields
    pub custom_name: Mutex<Option<String>>,
    pub lock_key: Mutex<Option<String>>,
    pub last_check_y: AtomicI32,
    /// Transient: whether the beacon is currently emitting effects (levels > 0
    /// and an unobstructed beam), used for activate/deactivate sound and
    /// advancement transitions.
    active: AtomicBool,
}

impl BeaconBlockEntity {
    pub const ID: &'static str = "minecraft:beacon";

    // ContainerData Property Constants
    pub const DATA_LEVELS: usize = 0;
    pub const DATA_PRIMARY: usize = 1;
    pub const DATA_SECONDARY: usize = 2;
    pub const NUM_DATA_VALUES: usize = 3;

    #[must_use]
    pub fn new(position: BlockPos) -> Self {
        Self {
            position,
            primary_effect: AtomicI32::new(-1),
            secondary_effect: AtomicI32::new(-1),
            levels: AtomicI32::new(0),
            dirty: AtomicBool::new(false),
            payment: Arc::new(Mutex::new(ItemStack::EMPTY.clone())),
            custom_name: Mutex::new(None),
            lock_key: Mutex::new(None),
            last_check_y: AtomicI32::new(position.0.y - 1),
            active: AtomicBool::new(false),
        }
    }

    /// Vanilla gate on `!beamSections.isEmpty()`: effects and the level
    /// update only run while the beacon has an unobstructed beam. A block with
    /// opacity 15 (any solid opaque block, except bedrock which vanilla lets
    /// beams pass through) between the beacon and the build limit kills the
    /// beam.
    pub fn beam_is_clear(&self, world: &Arc<World>) -> bool {
        let max_y = world.dimension.min_y + world.dimension.height;
        for y in (self.position.0.y + 1)..max_y {
            let state =
                world.get_block_state(&BlockPos::new(self.position.0.x, y, self.position.0.z));
            if state.opacity >= 15 && *Block::from_state_id(state.id) != Block::BEDROCK {
                return false;
            }
        }
        true
    }

    /// Replicates the Java `ContainerData` used to sync values to the `BeaconMenu`.
    ///
    /// The effect values use vanilla `encodeEffect`: the raw status effect
    /// id plus one, with `0` meaning "no effect" (the entity stores `-1`).
    pub fn get_data(&self, id: usize) -> i32 {
        match id {
            Self::DATA_LEVELS => self.levels.load(Ordering::Relaxed),
            Self::DATA_PRIMARY => self.primary_effect.load(Ordering::Relaxed) + 1,
            Self::DATA_SECONDARY => self.secondary_effect.load(Ordering::Relaxed) + 1,
            _ => 0,
        }
    }

    pub fn set_data(&self, id: usize, value: i32) {
        match id {
            Self::DATA_LEVELS => self.levels.store(value, Ordering::Relaxed),
            Self::DATA_PRIMARY => self.primary_effect.store(value - 1, Ordering::Relaxed),
            Self::DATA_SECONDARY => self.secondary_effect.store(value - 1, Ordering::Relaxed),
            _ => {}
        }
        self.mark_dirty();
    }

    /// Vanilla `BeaconBlockEntity.VALID_EFFECTS`: the effects a beacon can
    /// hold. IDs are the modern registry IDs (what the Java client sends in
    /// `ServerboundSetBeaconPacket`): speed 0, haste 2, strength 4,
    /// jump boost 7, regeneration 9, resistance 10.
    #[must_use]
    pub const fn is_valid_effect(effect_id: i32) -> bool {
        matches!(effect_id, 0 | 2 | 4 | 7 | 9 | 10)
    }

    /// Vanilla `BeaconMenu.filter`: effects outside `VALID_EFFECTS` become
    /// "no effect". Vanilla does not check the pyramid level here and does
    /// not disconnect on a bad value.
    #[must_use]
    pub const fn filter_effect(effect_id: Option<i32>) -> Option<i32> {
        match effect_id {
            Some(id) if Self::is_valid_effect(id) => Some(id),
            _ => None,
        }
    }

    /// Vanilla `BeaconMenu.updateEffects` -> `BeaconBlockEntity` `ContainerData.set`:
    /// stores the (filtered) primary/secondary effect and, while the beacon has
    /// an unobstructed beam, plays `BEACON_POWER_SELECT` for everyone nearby
    /// (the sound is played when the primary slot (index 1) is written).
    pub fn select_effects(&self, world: &Arc<World>, primary: Option<i32>, secondary: Option<i32>) {
        if self.beam_is_clear(world) {
            world.play_sound(
                Sound::BlockBeaconPowerSelect,
                SoundCategory::Blocks,
                &self.position.to_centered_f64(),
            );
        }
        self.primary_effect.store(
            Self::filter_effect(primary).unwrap_or(-1),
            Ordering::Relaxed,
        );
        self.secondary_effect.store(
            Self::filter_effect(secondary).unwrap_or(-1),
            Ordering::Relaxed,
        );
    }

    pub fn update_base(&self, world: &Arc<World>) -> i32 {
        let x = self.position.0.x;
        let y = self.position.0.y;
        let z = self.position.0.z;

        let mut current_level = 0;

        for level in 1..=4 {
            let layer_y = y - level;
            if layer_y < world.dimension.min_y {
                break;
            }

            let mut layer_valid = true;
            for dx in -level..=level {
                for dz in -level..=level {
                    let block_pos = BlockPos::new(x + dx, layer_y, z + dz);
                    let state = world.get_block_state(&block_pos);
                    let block = world.get_block(&block_pos);

                    if !block.has_tag(&rocketmc_data::tag::Block::MINECRAFT_BEACON_BASE_BLOCKS) {
                        layer_valid = false;
                        break;
                    }

                    // Optional: Stricter block type validations can happen here
                    let _ = state;
                }
                if !layer_valid {
                    break;
                }
            }

            if layer_valid {
                current_level = level;
            } else {
                break;
            }
        }

        current_level
    }

    pub fn apply_effects(&self, world: &Arc<World>, levels: i32) {
        let primary_id = self.primary_effect.load(Ordering::Relaxed);
        let secondary_id = self.secondary_effect.load(Ordering::Relaxed);

        if primary_id < 0 {
            return;
        }

        let primary_effect = StatusEffect::from_id(primary_id as u16);
        let secondary_effect = if secondary_id < 0 {
            None
        } else {
            StatusEffect::from_id(secondary_id as u16)
        };

        // Vanilla duration: (9 + levels * 2) * 20 ticks
        let duration_ticks = (9 + levels * 2) * 20;

        // Base amplifier: primary gets amp 1 (Level II) if secondary matches primary
        let base_amp = i32::from(levels >= 4 && primary_id == secondary_id);

        // Vanilla range is level * 10 + 10 blocks around the beacon, expanded
        // upward by the full dimension height (`AABB.expandTowards`).
        let range = f64::from(levels * 10 + 10);
        let pos = self.position.0.to_f64();
        let box_min = [pos.x - range, pos.y - range, pos.z - range];
        let box_max = [
            pos.x + range + 1.0,
            pos.y + range + 1.0 + f64::from(world.dimension.height),
            pos.z + range + 1.0,
        ];
        let bounds = BoundingBox::new_array(box_min, box_max);

        // Apply effect to all players in range
        let players = world.players.load();
        for player in players.iter() {
            if !bounds.intersects(&player.living_entity.entity.bounding_box.load()) {
                continue;
            }

            if let Some(effect) = primary_effect {
                player.add_effect(rocketmc_data::potion::Effect {
                    effect_type: effect,
                    duration: duration_ticks,
                    amplifier: base_amp as u8,
                    ambient: true,
                    show_particles: true,
                    show_icon: true,
                    blend: false,
                });
            }

            if levels >= 4
                && primary_id != secondary_id
                && let Some(effect) = secondary_effect
            {
                player.add_effect(rocketmc_data::potion::Effect {
                    effect_type: effect,
                    duration: duration_ticks,
                    amplifier: 0,
                    ambient: true,
                    show_particles: true,
                    show_icon: true,
                    blend: false,
                });
            }
        }
    }

    /// Vanilla `BeaconBlockEntity.serverTick` plays `ConstructBeacon` for
    /// nearby players only when the beacon turns active.
    fn trigger_construct_beacon(&self, world: &Arc<World>, levels: i32) {
        let (x, y, z) = (
            f64::from(self.position.0.x),
            f64::from(self.position.0.y),
            f64::from(self.position.0.z),
        );
        // Vanilla: new AABB(x, y - 4, z, x, y, z).inflate(10.0, 5.0, 10.0)
        let bounds = BoundingBox::new_array([x, y - 4.0, z], [x + 1.0, y + 1.0, z + 1.0])
            .expand_all(10.0)
            .expand(0.0, 5.0, 0.0);
        for player in world.players.load().iter() {
            if bounds.intersects(&player.living_entity.entity.bounding_box.load()) {
                player.trigger_advancement(
                    crate::entity::player::advancement::trigger::AdvancementTrigger::ConstructBeacon {
                        level: levels,
                    },
                );
            }
        }
    }
}

impl BlockEntity for BeaconBlockEntity {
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
        let primary = nbt
            .get_string("primary_effect")
            .and_then(|s| {
                StatusEffect::from_minecraft_name(s)
                    .or_else(|| StatusEffect::from_name(s))
                    .map(|e| e.id as i32)
            })
            .or_else(|| nbt.get_int("primary_effect"))
            .unwrap_or(-1);
        let secondary = nbt
            .get_string("secondary_effect")
            .and_then(|s| {
                StatusEffect::from_minecraft_name(s)
                    .or_else(|| StatusEffect::from_name(s))
                    .map(|e| e.id as i32)
            })
            .or_else(|| nbt.get_int("secondary_effect"))
            .unwrap_or(-1);
        let levels = nbt.get_int("Levels").unwrap_or(0);
        let custom_name = nbt
            .get_string("CustomName")
            .or_else(|| nbt.get_string("custom_name"))
            .map(std::string::ToString::to_string);
        let lock_key = nbt.get_string("Lock").map(std::string::ToString::to_string);

        Self {
            position,
            primary_effect: AtomicI32::new(primary),
            secondary_effect: AtomicI32::new(secondary),
            levels: AtomicI32::new(levels),
            dirty: AtomicBool::new(false),
            payment: Arc::new(Mutex::new(ItemStack::EMPTY.clone())),
            custom_name: Mutex::new(custom_name),
            lock_key: Mutex::new(lock_key),
            last_check_y: AtomicI32::new(position.0.y - 1),
            active: AtomicBool::new(false),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        let primary = self.primary_effect.load(Ordering::Relaxed);
        if primary >= 0 {
            if let Some(eff) = <StatusEffect as IDSetContent>::from_id(primary as u16) {
                nbt.put_string("primary_effect", eff.minecraft_name.to_string());
            } else {
                nbt.put_int("primary_effect", primary);
            }
        }
        let secondary = self.secondary_effect.load(Ordering::Relaxed);
        if secondary >= 0 {
            if let Some(eff) = <StatusEffect as IDSetContent>::from_id(secondary as u16) {
                nbt.put_string("secondary_effect", eff.minecraft_name.to_string());
            } else {
                nbt.put_int("secondary_effect", secondary);
            }
        }
        nbt.put_int("Levels", self.levels.load(Ordering::Relaxed));

        if let Some(name) = &*self
            .custom_name
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            nbt.put_string("CustomName", name.clone());
        }
        if let Some(lock) = &*self
            .lock_key
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            nbt.put_string("Lock", lock.clone());
        }
    }

    fn tick(&self, world: &Arc<World>) {
        // Vanilla `BeaconBlockEntity.serverTick` updates the pyramid and the
        // effects only every 80 game ticks, and only with an unobstructed
        // beam; the ambient/activate/deactivate sounds follow the same clock.
        // Note: vanilla keys this on the game time (`level.getGameTime()`),
        // which here is `get_world_age`, not the time of day.
        if world.get_world_age() % 80 != 0 {
            return;
        }

        let beam_clear = self.beam_is_clear(world);

        // Vanilla only refreshes `levels` while the beam is up; a blocked
        // beam leaves the stored level untouched but stops the effects.
        let previous_levels = self.levels.load(Ordering::Relaxed);
        if beam_clear {
            self.levels
                .store(self.update_base(world), Ordering::Relaxed);
        }
        let levels = self.levels.load(Ordering::Relaxed);

        if beam_clear && levels > 0 {
            self.apply_effects(world, levels);
            world.play_sound(
                Sound::BlockBeaconAmbient,
                SoundCategory::Blocks,
                &self.position.to_centered_f64(),
            );
        }

        // Vanilla keys the activate/deactivate sounds and the
        // `ConstructBeacon` trigger on the level changing between zero and
        // non-zero, not on the beam being blocked.
        let was_active = previous_levels > 0;
        let is_active = levels > 0;
        self.active.store(is_active, Ordering::Relaxed);
        if !was_active && is_active {
            world.play_sound(
                Sound::BlockBeaconActivate,
                SoundCategory::Blocks,
                &self.position.to_centered_f64(),
            );
            self.trigger_construct_beacon(world, levels);
        } else if was_active && !is_active {
            world.play_sound(
                Sound::BlockBeaconDeactivate,
                SoundCategory::Blocks,
                &self.position.to_centered_f64(),
            );
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        let primary = self.primary_effect.load(Ordering::Relaxed);
        if primary >= 0 {
            if let Some(eff) = <StatusEffect as IDSetContent>::from_id(primary as u16) {
                nbt.put_string("primary_effect", eff.minecraft_name.to_string());
            } else {
                nbt.put_int("primary_effect", primary);
            }
        }
        let secondary = self.secondary_effect.load(Ordering::Relaxed);
        if secondary >= 0 {
            if let Some(eff) = <StatusEffect as IDSetContent>::from_id(secondary as u16) {
                nbt.put_string("secondary_effect", eff.minecraft_name.to_string());
            } else {
                nbt.put_int("secondary_effect", secondary);
            }
        }
        nbt.put_int("Levels", self.levels.load(Ordering::Relaxed));
        if let Ok(name) = self.custom_name.try_lock()
            && let Some(ref name) = *name
        {
            nbt.put_string("CustomName", name.clone());
        }
        if let Ok(lock) = self.lock_key.try_lock()
            && let Some(ref lock) = *lock
        {
            nbt.put_string("Lock", lock.clone());
        }
        Some(nbt)
    }

    fn bedrock_block_actor_data(
        &self,
        _state_id: rocketmc_data::BlockStateId,
    ) -> Option<NbtCompound> {
        let name_guard = self.custom_name.lock().ok();
        let name = name_guard.as_ref().and_then(|n| n.as_deref());
        Some(build_beacon_actor(
            self.position,
            self.primary_effect.load(Ordering::Relaxed),
            self.secondary_effect.load(Ordering::Relaxed),
            name,
        ))
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    // The beacon implements its 1-slot payment `Inventory` itself; without
    // this override the block's `get_screen_handler_factory` sees the default
    // `None` and right-clicking the beacon does nothing.
    fn get_inventory(self: Arc<Self>) -> Option<Arc<dyn rocketmc_inventory::Inventory>> {
        Some(self)
    }

    fn to_property_delegate(self: Arc<Self>) -> Option<Arc<dyn PropertyDelegate>> {
        Some(self as Arc<dyn PropertyDelegate>)
    }
}

impl Inventory for BeaconBlockEntity {
    fn size(&self) -> usize {
        1
    }

    fn is_empty(&self) -> bool {
        self.payment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    }

    fn get_stack(&self, slot: usize) -> ItemStack {
        if slot == 0 {
            self.payment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        } else {
            ItemStack::EMPTY.clone()
        }
    }

    fn remove_stack(&self, slot: usize) -> ItemStack {
        if slot == 0 {
            let mut removed = ItemStack::EMPTY.clone();
            let mut guard = self
                .payment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::swap(&mut removed, &mut *guard);
            self.mark_dirty();
            removed
        } else {
            ItemStack::EMPTY.clone()
        }
    }

    fn remove_stack_specific(&self, slot: usize, amount: u8) -> ItemStack {
        if slot == 0 {
            let mut stack = self
                .payment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if stack.is_empty() {
                return ItemStack::EMPTY.clone();
            }
            let res = stack.split(amount);
            self.mark_dirty();
            res
        } else {
            ItemStack::EMPTY.clone()
        }
    }

    fn set_stack(&self, slot: usize, stack: ItemStack) {
        if slot == 0 {
            *self
                .payment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = stack;
            self.mark_dirty();
        }
    }

    fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl PropertyDelegate for BeaconBlockEntity {
    fn get_property(&self, index: i32) -> i32 {
        self.get_data(index.max(0) as usize)
    }

    fn set_property(&self, index: i32, value: i32) {
        if index >= 0 {
            self.set_data(index as usize, value);
        }
    }

    fn get_properties_size(&self) -> i32 {
        Self::NUM_DATA_VALUES as i32
    }
}

impl Clearable for BeaconBlockEntity {
    fn clear(&self) {
        if let Ok(mut payment) = self.payment.try_lock() {
            *payment = ItemStack::EMPTY.clone();
        }
    }
}

/// Builds the Bedrock block-actor NBT for beacons.
#[must_use]
pub fn build_beacon_actor(
    position: BlockPos,
    primary: i32,
    secondary: i32,
    custom_name: Option<&str>,
) -> NbtCompound {
    super::bedrock::BedrockBlockActorBuilder::new("Beacon", position)
        .movable(false)
        .custom_name(custom_name)
        .put_int("primary", if primary >= 0 { primary + 1 } else { 0 })
        .put_int("secondary", if secondary >= 0 { secondary + 1 } else { 0 })
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beacon_actor_builder() {
        let pos = BlockPos::new(5, 64, 5);
        let nbt = build_beacon_actor(pos, 0, -1, None);
        assert_eq!(nbt.get_string("id"), Some("Beacon"));
        assert_eq!(nbt.get_int("primary"), Some(1));
        assert_eq!(nbt.get_int("secondary"), Some(0));
        assert_eq!(nbt.get_bool("isMovable"), Some(false));
    }
}

#[cfg(test)]
mod effect_tests {
    use super::*;

    #[test]
    fn valid_effects_use_registry_ids() {
        assert_eq!(StatusEffect::SPEED.id, 0);
        for e in [
            &StatusEffect::SPEED,
            &StatusEffect::HASTE,
            &StatusEffect::STRENGTH,
            &StatusEffect::JUMP_BOOST,
            &StatusEffect::REGENERATION,
            &StatusEffect::RESISTANCE,
        ] {
            assert!(BeaconBlockEntity::is_valid_effect(i32::from(e.id)));
        }
        assert!(!BeaconBlockEntity::is_valid_effect(i32::from(
            StatusEffect::SLOWNESS.id
        )));
        assert_eq!(BeaconBlockEntity::filter_effect(Some(1)), None);
        assert_eq!(BeaconBlockEntity::filter_effect(Some(0)), Some(0));
    }
}
