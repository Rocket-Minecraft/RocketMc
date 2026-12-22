use super::BlockEntity;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_nbt::tag::NbtTag;
use rocketmc_util::math::position::BlockPos;
use rustc_hash::FxHashSet;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};

use rocketmc_data::Block;
use rocketmc_data::block_properties::{VaultLikeProperties, VaultState};
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::world::WorldEvent;
use rocketmc_world::world::BlockFlags;
use uuid::Uuid;

use crate::world::World;

/// Vanilla `VaultBlockEntity`: shutter animation (20 ticks) and delay between ejected rewards.
const UNLOCK_TICKS: i32 = 20;
const EJECT_DELAY_TICKS: i32 = 20;
/// Vanilla `VaultConfig` defaults.
const ACTIVATION_RANGE: f64 = 4.0;
const DEACTIVATION_RANGE: f64 = 4.5;

pub struct VaultBlockEntity {
    pub position: BlockPos,
    pub config: Mutex<Option<NbtCompound>>,
    pub server_data: Mutex<Option<NbtCompound>>,
    pub shared_data: Mutex<Option<NbtCompound>>,
    pub rewarded_players: Mutex<FxHashSet<Uuid>>,
    /// Rewards still to be ejected, in order.
    pending_loot: Mutex<Vec<ItemStack>>,
    stage_timer: AtomicI32,
    total_loot: AtomicI32,
    dirty: AtomicBool,
}

impl BlockEntity for VaultBlockEntity {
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
        Self {
            position,
            config: Mutex::new(nbt.get_compound("config").cloned()),
            server_data: Mutex::new(nbt.get_compound("server_data").cloned()),
            shared_data: Mutex::new(nbt.get_compound("shared_data").cloned()),
            rewarded_players: Mutex::new(Self::read_rewarded_players(nbt)),
            pending_loot: Mutex::new(
                nbt.get_list("rocketmc_pending_loot")
                    .map(|list| {
                        list.iter()
                            .filter_map(|tag| match tag {
                                NbtTag::Compound(compound) => ItemStack::read_item_stack(compound),
                                _ => None,
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            ),
            stage_timer: AtomicI32::new(nbt.get_int("rocketmc_stage_timer").unwrap_or(0).max(0)),
            total_loot: AtomicI32::new(nbt.get_int("rocketmc_total_loot").unwrap_or(0).max(0)),
            dirty: AtomicBool::new(false),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        // Mirror the rewarded players into vanilla's
        // `server_data.rewarded_players` too, so worlds saved by RocketMC keep
        // the reward-claim state when opened by the official server.
        let mut server_data = self
            .server_data
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .unwrap_or_default();
        server_data.put_list("rewarded_players", self.rewarded_player_tags());
        nbt.put_compound("server_data", server_data);

        if let Ok(cfg) = self.config.lock()
            && let Some(cfg) = cfg.as_ref()
        {
            nbt.put_compound("config", cfg.clone());
        }
        if let Ok(shared) = self.shared_data.lock()
            && let Some(shared) = shared.as_ref()
        {
            nbt.put_compound("shared_data", shared.clone());
        }

        // Keep server-only vault state out of the client chunk-data payload.
        // The custom prefix avoids colliding with vanilla's VaultServerData fields.
        nbt.put_list("rocketmc_rewarded_players", self.rewarded_player_tags());
        if let Ok(loot) = self.pending_loot.lock() {
            let stacks = loot
                .iter()
                .map(|stack| {
                    let mut compound = NbtCompound::new();
                    stack.write_item_stack(&mut compound);
                    NbtTag::Compound(compound)
                })
                .collect();
            nbt.put_list("rocketmc_pending_loot", stacks);
        }
        nbt.put_int(
            "rocketmc_stage_timer",
            self.stage_timer.load(Ordering::Relaxed).max(0),
        );
        nbt.put_int(
            "rocketmc_total_loot",
            self.total_loot.load(Ordering::Relaxed).max(0),
        );
    }

    fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Relaxed)
    }

    fn clear_dirty(&self) {
        self.dirty.store(false, Ordering::Relaxed);
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        if let Ok(shared) = self.shared_data.try_lock()
            && let Some(ref shared) = *shared
        {
            nbt.put_compound("shared_data", shared.clone());
        }
        Some(nbt)
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn tick(&self, world: &Arc<World>) {
        let pos = self.position;
        if world.get_block(&pos) != &Block::VAULT {
            return;
        }
        let mut props = VaultLikeProperties::from_state_id(world.get_block_state_id(&pos));
        let center = pos.to_centered_f64();

        match props.vault_state {
            VaultState::Inactive | VaultState::Active => {
                // Vanilla checks for connected players once a second.
                if world.get_world_age() % 20 != 0 {
                    return;
                }
                let near = |range: f64| !world.get_nearby_players(center, range).is_empty();
                let (target, sound, event) =
                    if props.vault_state == VaultState::Inactive && near(ACTIVATION_RANGE) {
                        (
                            VaultState::Active,
                            Sound::BlockVaultActivate,
                            WorldEvent::AnimationVaultActivate,
                        )
                    } else if props.vault_state == VaultState::Active && !near(DEACTIVATION_RANGE) {
                        (
                            VaultState::Inactive,
                            Sound::BlockVaultDeactivate,
                            WorldEvent::AnimationVaultDeactivate,
                        )
                    } else {
                        return;
                    };
                props.vault_state = target;
                world.set_block_state(
                    &pos,
                    props.to_state_id(&Block::VAULT),
                    BlockFlags::NOTIFY_ALL,
                );
                world.play_sound(sound, SoundCategory::Blocks, &center);
                world.sync_world_event(event, pos, i32::from(props.ominous));
            }
            VaultState::Unlocking => {
                self.dirty.store(true, Ordering::Relaxed);
                if self.stage_timer.fetch_sub(1, Ordering::Relaxed) <= 1 {
                    props.vault_state = VaultState::Ejecting;
                    world.set_block_state(
                        &pos,
                        props.to_state_id(&Block::VAULT),
                        BlockFlags::NOTIFY_ALL,
                    );
                    self.stage_timer.store(EJECT_DELAY_TICKS, Ordering::Relaxed);
                }
            }
            VaultState::Ejecting => {
                self.dirty.store(true, Ordering::Relaxed);
                if self.stage_timer.fetch_sub(1, Ordering::Relaxed) > 1 {
                    return;
                }
                self.stage_timer.store(EJECT_DELAY_TICKS, Ordering::Relaxed);
                let (next, remaining) = {
                    let mut loot = self
                        .pending_loot
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let next = if loot.is_empty() {
                        None
                    } else {
                        Some(loot.remove(0))
                    };
                    (next, loot.len())
                };
                if let Some(stack) = next {
                    // Vanilla: the eject pitch rises from 0.8 to 1.2 over the rewards.
                    let total = self.total_loot.load(Ordering::Relaxed).max(1) as f32;
                    let progress = 1.0 - remaining as f32 / total;
                    world.drop_stack(&pos.up(), stack);
                    world.play_sound_fine(
                        Sound::BlockVaultEjectItem,
                        SoundCategory::Blocks,
                        &center,
                        1.0,
                        0.4f32.mul_add(progress, 0.8),
                    );
                    world.sync_world_event(WorldEvent::AnimationVaultEjectItem, pos, 0);
                } else {
                    world.play_sound(
                        Sound::BlockVaultCloseShutter,
                        SoundCategory::Blocks,
                        &center,
                    );
                    props.vault_state = VaultState::Active;
                    world.set_block_state(
                        &pos,
                        props.to_state_id(&Block::VAULT),
                        BlockFlags::NOTIFY_ALL,
                    );
                }
            }
        }
    }
}

impl VaultBlockEntity {
    /// Queue the rewards and start the unlock animation timer.
    pub fn start_unlocking(&self, loot: Vec<ItemStack>) {
        self.total_loot.store(loot.len() as i32, Ordering::Relaxed);
        *self
            .pending_loot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = loot;
        self.stage_timer.store(UNLOCK_TICKS, Ordering::Relaxed);
        self.dirty.store(true, Ordering::Relaxed);
    }

    pub const ID: &'static str = "minecraft:vault";

    #[must_use]
    pub fn new(position: BlockPos) -> Self {
        Self {
            position,
            config: Mutex::new(None),
            server_data: Mutex::new(None),
            shared_data: Mutex::new(None),
            rewarded_players: Mutex::new(FxHashSet::default()),
            pending_loot: Mutex::new(Vec::new()),
            stage_timer: AtomicI32::new(0),
            total_loot: AtomicI32::new(0),
            dirty: AtomicBool::new(false),
        }
    }

    pub fn has_rewarded(&self, player_id: &Uuid) -> bool {
        self.rewarded_players
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(player_id)
    }

    pub fn mark_rewarded(&self, player_id: Uuid) {
        self.rewarded_players
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(player_id);
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// The rewarded-player list in the wire format vanilla
    /// `VaultServerData.CODEC` uses: int-array UUIDs.
    fn rewarded_player_tags(&self) -> Vec<NbtTag> {
        self.rewarded_players
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|uuid| uuid_to_int_array(*uuid))
            .collect()
    }

    /// Reads the rewarded players from the custom key, falling back to
    /// vanilla's `server_data.rewarded_players` so worlds imported from the
    /// official server keep their reward-claim state.
    fn read_rewarded_players(nbt: &NbtCompound) -> FxHashSet<Uuid> {
        let mut players = FxHashSet::default();
        if let Some(list) = nbt.get_list("rocketmc_rewarded_players") {
            for uuid in list.iter().filter_map(int_array_uuid) {
                players.insert(uuid);
            }
            return players;
        }
        if let Some(list) = nbt
            .get_compound("server_data")
            .and_then(|data| data.get_list("rewarded_players"))
        {
            for uuid in list.iter().filter_map(int_array_uuid) {
                players.insert(uuid);
            }
        }
        players
    }
}

/// Vanilla `UUIDUtil.CODEC`: a UUID as four big-endian ints.
fn uuid_to_int_array(uuid: Uuid) -> NbtTag {
    let value = uuid.as_u128();
    NbtTag::IntArray(vec![
        (value >> 96) as i32,
        ((value >> 64) & 0xFFFF_FFFF) as i32,
        ((value >> 32) & 0xFFFF_FFFF) as i32,
        (value & 0xFFFF_FFFF) as i32,
    ])
}

fn int_array_uuid(tag: &NbtTag) -> Option<Uuid> {
    let NbtTag::IntArray(parts) = tag else {
        return None;
    };
    if parts.len() != 4 {
        return None;
    }
    let value = ((parts[0] as u128) << 96)
        | (((parts[1] as u32) as u128) << 64)
        | (((parts[2] as u32) as u128) << 32)
        | ((parts[3] as u32) as u128);
    Some(Uuid::from_u128(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rocketmc_data::item::Item;

    #[test]
    fn vault_persists_reward_players_and_pending_ejection() {
        let pos = BlockPos::new(3, 64, -2);
        let vault = VaultBlockEntity::new(pos);
        let rewarded_player = Uuid::from_u128(0x1122_3344_5566_7788_99AA_BBCC_DDEE_FF00);
        vault.mark_rewarded(rewarded_player);
        vault.start_unlocking(vec![ItemStack::new(2, &Item::DIAMOND)]);
        vault.stage_timer.store(13, Ordering::Relaxed);
        vault.total_loot.store(4, Ordering::Relaxed);

        let mut nbt = NbtCompound::new();
        vault.write_nbt(&mut nbt);
        let loaded = VaultBlockEntity::from_nbt(&nbt, pos);

        assert!(loaded.has_rewarded(&rewarded_player));
        assert_eq!(loaded.stage_timer.load(Ordering::Relaxed), 13);
        assert_eq!(loaded.total_loot.load(Ordering::Relaxed), 4);
        let pending = loaded
            .pending_loot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].item.registry_key, "diamond");
        assert_eq!(pending[0].item_count, 2);
    }

    #[test]
    fn vault_imports_vanilla_rewarded_players() {
        // A vault saved by the official server keeps its claim state in
        // `server_data.rewarded_players`; RocketMC must read it when the
        // custom key is absent.
        let pos = BlockPos::new(0, 64, 0);
        let rewarded = Uuid::from_u128(0x89AB_CDEF_0123_4567_89AB_CDEF_0123_4567);
        let mut nbt = NbtCompound::new();
        let mut server_data = NbtCompound::new();
        server_data.put_list("rewarded_players", vec![uuid_to_int_array(rewarded)]);
        nbt.put_compound("server_data", server_data);

        let loaded = VaultBlockEntity::from_nbt(&nbt, pos);
        assert!(loaded.has_rewarded(&rewarded));

        // Saving mirrors the claim state back into the vanilla key.
        let mut saved = NbtCompound::new();
        loaded.write_nbt(&mut saved);
        let roundtrip = VaultBlockEntity::from_nbt(&saved, pos);
        assert!(roundtrip.has_rewarded(&rewarded));
    }
}
