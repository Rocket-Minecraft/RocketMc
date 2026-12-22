use std::sync::{Arc, Mutex};

use rocketmc_data::Block;
use rocketmc_data::block_properties::BeeNestLikeProperties;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_nbt::tag::NbtTag;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::world::BlockFlags;

use crate::entity::EntityBase;
use crate::entity::player::Player;
use crate::plugin::api::events::entity::entity_target::TargetReason;
use crate::world::World;

use super::BlockEntity;

/// Vanilla `BeehiveBlockEntity`: houses up to three bees, releasing them during
/// the day in dry weather and collecting honey when they come back out.
pub struct BeehiveBlockEntity {
    pub position: BlockPos,
    pub bees: Mutex<Option<Vec<NbtTag>>>,
    pub flower_pos: Mutex<Option<BlockPos>>,
}

/// A bee as it is stored in the hive: the entity's NBT plus vanilla's stay
/// counters. Vanilla keys: `entity_data`, `ticks_in_hive`, `min_ticks_in_hive`.
struct StoredBee {
    entity_data: NbtCompound,
    ticks_in_hive: i32,
    min_ticks_in_hive: i32,
}

impl StoredBee {
    /// The minimum amount of time a bee stays before coming back out.
    const DEFAULT_MIN_OCCUPATION_TICKS: i32 = 2400;

    /// Vanilla `BeehiveBlockEntity.IGNORED_BEE_TAGS`: per-entity state that must
    /// not be restored when a bee leaves the hive. Keeping `Pos` in particular
    /// made the released bee reappear at the position it entered from, and a
    /// kept `UUID` collided with the entity that had just been removed.
    const IGNORED_BEE_TAGS: [&'static str; 27] = [
        "Air",
        "drop_chances",
        "equipment",
        "Brain",
        "CanPickUpLoot",
        "DeathTime",
        "fall_distance",
        "FallDistance",
        "FallFlying",
        "Fire",
        "HurtByTimestamp",
        "HurtTime",
        "LeftHanded",
        "Motion",
        "NoGravity",
        "OnGround",
        "PortalCooldown",
        "Pos",
        "Rotation",
        "sleeping_pos",
        "CannotEnterHiveTicks",
        "TicksSincePollination",
        "CropsGrownSincePollination",
        "hive_pos",
        "HivePos",
        "Passengers",
        "UUID",
    ];

    fn strip_ignored_tags(entity_data: &mut NbtCompound) {
        for tag in Self::IGNORED_BEE_TAGS {
            entity_data.child_tags.remove(tag);
        }
        entity_data.child_tags.remove("leash");
    }

    fn from_nbt(tag: &NbtTag) -> Option<Self> {
        let compound = tag.extract_compound()?;
        if let Some(entity_data) = compound.get_compound("entity_data") {
            // The vanilla format.
            Some(Self {
                entity_data: entity_data.clone(),
                ticks_in_hive: compound.get_int("ticks_in_hive").unwrap_or(0),
                min_ticks_in_hive: compound
                    .get_int("min_ticks_in_hive")
                    .unwrap_or(Self::DEFAULT_MIN_OCCUPATION_TICKS),
            })
        } else {
            // The pre-v23 storage this codebase wrote: the raw bee NBT.
            Some(Self {
                entity_data: compound.clone(),
                ticks_in_hive: 0,
                min_ticks_in_hive: Self::DEFAULT_MIN_OCCUPATION_TICKS,
            })
        }
    }

    fn to_nbt(&self) -> NbtTag {
        let mut compound = NbtCompound::new();
        compound.put_compound("entity_data", self.entity_data.clone());
        compound.put_int("ticks_in_hive", self.ticks_in_hive);
        compound.put_int("min_ticks_in_hive", self.min_ticks_in_hive);
        compound.into()
    }
}

impl BlockEntity for BeehiveBlockEntity {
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
        let bees = nbt
            .get_list("bees")
            .or_else(|| nbt.get_list("Bees"))
            .map(<[_]>::to_vec);
        let flower_pos = nbt
            .get_int_array("flower_pos")
            .and_then(|arr| (arr.len() == 3).then(|| BlockPos::new(arr[0], arr[1], arr[2])))
            .or_else(|| {
                nbt.get_compound("flower_pos")
                    .or_else(|| nbt.get_compound("FlowerPos"))
                    .map(|c| {
                        BlockPos::new(
                            c.get_int("X").or_else(|| c.get_int("x")).unwrap_or(0),
                            c.get_int("Y").or_else(|| c.get_int("y")).unwrap_or(0),
                            c.get_int("Z").or_else(|| c.get_int("z")).unwrap_or(0),
                        )
                    })
            });
        Self {
            position,
            bees: Mutex::new(bees),
            flower_pos: Mutex::new(flower_pos),
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        if let Ok(b) = self.bees.lock()
            && let Some(b) = b.as_ref()
        {
            nbt.put_list("bees", b.clone());
        }
        if let Ok(fp) = self.flower_pos.lock()
            && let Some(fp) = fp.as_ref()
        {
            nbt.put(
                "flower_pos",
                rocketmc_nbt::tag::NbtTag::IntArray(vec![fp.0.x, fp.0.y, fp.0.z]),
            );
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        if let Ok(bees) = self.bees.try_lock()
            && let Some(ref b) = *bees
        {
            nbt.put_list("bees", b.clone());
        }
        if let Ok(flower_pos) = self.flower_pos.try_lock()
            && let Some(ref fp) = *flower_pos
        {
            nbt.put(
                "flower_pos",
                rocketmc_nbt::tag::NbtTag::IntArray(vec![fp.0.x, fp.0.y, fp.0.z]),
            );
        }
        Some(nbt)
    }

    fn collect_item_components(&self, stack: &mut rocketmc_data::item_stack::ItemStack) {
        if let Ok(bees) = self.bees.lock()
            && let Some(bees) = bees.as_ref()
            && !bees.is_empty()
        {
            stack.set_data_component(rocketmc_data::data_component_impl::BeesImpl {
                bees: bees.clone(),
            });
        }
    }

    fn apply_item_components(&self, stack: &rocketmc_data::item_stack::ItemStack) {
        if let Some(bees) =
            stack.get_data_component::<rocketmc_data::data_component_impl::BeesImpl>()
            && !bees.bees.is_empty()
        {
            *self
                .bees
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(bees.bees.clone());
        }
    }

    fn tick(&self, world: &Arc<World>) {
        // Vanilla `BeehiveBlockEntity.tick`: every stored bee ages its stay,
        // and during the day in dry weather bees that stayed their minimum
        // occupation time leave the hive.
        let night = world
            .level_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_night();
        let raining = world.is_raining();

        let mut bees = self
            .bees
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(list) = bees.as_mut() else {
            return;
        };
        if list.is_empty() {
            return;
        }

        let mut keep: Vec<NbtTag> = Vec::new();
        let mut release: Vec<StoredBee> = Vec::new();
        for entry in std::mem::take(list) {
            match StoredBee::from_nbt(&entry) {
                Some(mut bee) => {
                    bee.ticks_in_hive += 1;
                    if !night && !raining && bee.ticks_in_hive >= bee.min_ticks_in_hive {
                        release.push(bee);
                    } else {
                        keep.push(bee.to_nbt());
                    }
                }
                None => keep.push(entry),
            }
        }
        *list = keep;
        drop(bees);

        // Vanilla `releaseOccupant`: a bee that cannot be released (the block in
        // front of the hive is solid, or the spawn failed) stays inside instead
        // of being lost.
        for bee in release {
            if let Err(bee) = self.release_bee(world, bee) {
                self.bees
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get_or_insert_with(Vec::new)
                    .push(bee.to_nbt());
            }
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl BeehiveBlockEntity {
    pub const ID: &'static str = "minecraft:beehive";
    /// Vanilla `BeehiveBlockEntity.MAX_BEES`.
    pub const MAX_BEES: usize = 3;
    /// Vanilla `BeehiveBlockEntity.MIN_MIN_OCCUPATION_TICKS`-style stay for
    /// bees that entered on their own.
    pub const ENTER_MIN_OCCUPATION_TICKS: i32 = 2400;

    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            bees: Mutex::new(None),
            flower_pos: Mutex::new(None),
        }
    }

    /// Number of bees currently stored in the hive.
    #[must_use]
    pub fn bee_count(&self) -> usize {
        self.bees
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map_or(0, Vec::len)
    }

    /// Vanilla `BeehiveBlockEntity.tryEnterHive`: store the bee's NBT inside
    /// the hive and play `block.beehive.enter`.
    ///
    /// The caller removes the bee entity afterwards when this returns `true`.
    pub fn try_enter_hive(&self, world: &Arc<World>, mut bee_nbt: NbtCompound) -> bool {
        let mut bees = self
            .bees
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if bees
            .as_ref()
            .is_some_and(|list| list.len() >= Self::MAX_BEES)
        {
            return false;
        }

        StoredBee::strip_ignored_tags(&mut bee_nbt);
        bees.get_or_insert_with(Vec::new).push(
            StoredBee {
                entity_data: bee_nbt,
                ticks_in_hive: 0,
                min_ticks_in_hive: Self::ENTER_MIN_OCCUPATION_TICKS,
            }
            .to_nbt(),
        );
        drop(bees);

        world.play_sound(
            Sound::BlockBeehiveEnter,
            SoundCategory::Blocks,
            &self.position.to_f64(),
        );
        true
    }

    /// Vanilla `BeehiveBlockEntity.releaseBee`: spawn the bee in front of the
    /// hive playing `block.beehive.exit`. A released bee with nectar deposits
    /// it as honey (capped at level 5, with vanilla's 1% double increment) and
    /// comes out empty, remembering this hive as home.
    ///
    /// Returns the bee back when it could not come out so the caller keeps it.
    fn release_bee(&self, world: &Arc<World>, bee: StoredBee) -> Result<(), StoredBee> {
        let position = self.position;
        let state_id = world.get_block_state_id(&position);
        let props = BeeNestLikeProperties::from_state_id(state_id);
        let offset = props.r#facing.to_offset();

        // Vanilla: bees do not leave through a front face with a collision shape.
        let front = BlockPos::new(
            position.0.x + offset.x,
            position.0.y,
            position.0.z + offset.z,
        );
        if world
            .get_block_state(&front)
            .get_block_collision_shapes()
            .next()
            .is_some()
        {
            return Err(bee);
        }

        // Vanilla spawns the bee at the hive's front face.
        let spawn = Vector3::new(
            f64::from(position.0.x + offset.x) + 0.5,
            f64::from(position.0.y) + 0.5,
            f64::from(position.0.z + offset.z) + 0.5,
        );

        // Work on a copy so a failed release hands the bee back untouched.
        let mut data = bee.entity_data.clone();
        let delivers_nectar = data.get_bool("HasNectar").unwrap_or(false);
        if delivers_nectar {
            data.put_bool("HasNectar", false);
        }
        StoredBee::strip_ignored_tags(&mut data);

        // The released bee calls this hive home and waits a moment before it
        // can re-enter (vanilla sets 400 ticks).
        data.put(
            "HivePos",
            NbtTag::IntArray(vec![position.0.x, position.0.y, position.0.z]),
        );
        data.put_int("CannotEnterHiveTicks", Self::REENTER_DELAY_TICKS);

        let Some(entity) = crate::entity::r#type::load_entity_from_nbt(&data, spawn, world) else {
            return Err(bee);
        };
        if !world.spawn_entity(entity) {
            return Err(bee);
        }

        if delivers_nectar {
            // Deliver the nectar: honey level +1, capped at 5; vanilla has a 1%
            // chance of the bee delivering two levels.
            let honey = (props.honey_level + if rand::random::<f32>() < 0.01 { 2 } else { 1 })
                .min(Self::MAX_HONEY_LEVEL);
            if honey != props.honey_level {
                let mut new_props = props;
                new_props.honey_level = honey;
                let block = world.get_block(&position);
                world.set_block_state(
                    &position,
                    new_props.to_state_id(block),
                    BlockFlags::NOTIFY_ALL,
                );
            }
        }
        world.play_sound(
            Sound::BlockBeehiveExit,
            SoundCategory::Blocks,
            &position.to_f64(),
        );
        Ok(())
    }

    /// Vanilla empty beehive: honey can be harvested at level 5.
    pub const MAX_HONEY_LEVEL: u8 = 5;
    /// Vanilla re-entry prevention after leaving a hive.
    pub const REENTER_DELAY_TICKS: i32 = 400;

    /// Whether the block at `position` is still a hive (or nest).
    #[must_use]
    pub fn is_hive_at(world: &World, position: &BlockPos) -> bool {
        let (block, _) = world.get_block_and_state(position);
        block == &Block::BEEHIVE || block == &Block::BEE_NEST
    }

    /// Vanilla `CampfireBlock.isSmokeyPos`: a lit campfire up to five blocks
    /// straight below the hive keeps the bees calm while honey is harvested.
    #[must_use]
    pub fn is_sedated(world: &World, pos: &BlockPos) -> bool {
        crate::block::blocks::campfire::CampfireBlock::is_smokey_pos(world, pos)
    }

    /// Vanilla `BeehiveBlock.releaseBeesAndResetHoneyLevel` without a
    /// sedating campfire: the hive's own bees are released angry at the
    /// harvesting player, and every bee inside an (8, 6, 8)-inflated box
    /// around the hive (`BeehiveBlockEntity.angerAllBees`) turns angry too.
    pub fn anger_bees_on_harvest(world: &Arc<World>, pos: &BlockPos, player: &Arc<Player>) {
        // Release the stored bees angry, like breaking the hive would.
        if let Some(entity) = world.get_block_entity(pos)
            && let Some(hive) = entity.as_any().downcast_ref::<Self>()
        {
            hive.release_all_bees_angry(world, player);
        }

        // Anger bees that are flying around outside the hive.
        let anger_box = rocketmc_util::math::boundingbox::BoundingBox::new(
            Vector3::new(
                f64::from(pos.0.x) - 8.0,
                f64::from(pos.0.y) - 6.0,
                f64::from(pos.0.z) - 8.0,
            ),
            Vector3::new(
                f64::from(pos.0.x) + 9.0,
                f64::from(pos.0.y) + 7.0,
                f64::from(pos.0.z) + 9.0,
            ),
        );
        let mut targets: Vec<Arc<dyn EntityBase>> = Vec::new();
        world.extend_entities_in_box_where(&mut targets, usize::MAX, anger_box, |entity| {
            entity.get_entity().entity_type == &rocketmc_data::entity::EntityType::BEE
                && entity.get_entity().is_alive()
        });

        for entity in targets {
            let Some(mob) = entity.get_mob() else {
                continue;
            };
            if let Some(neutral) = mob.as_neutral() {
                neutral.set_persistent_anger_target(Some(player.gameprofile.id));
                // Vanilla: 400 + random(400) anger ticks.
                let anger_ticks = 400 + rand::random_range(0..400i32);
                neutral.set_time_to_remain_angry(anger_ticks);
            }
        }
    }

    /// Vanilla `BeehiveBlock.playerDestroy`: breaking a hive without silk
    /// touch releases every stored bee angry at the player. With silk touch the
    /// bees stay inside the dropped hive via the `bees` item component.
    pub fn release_all_bees_angry(&self, world: &Arc<World>, player: &Arc<Player>) {
        let player_uuid = player.gameprofile.id;
        let bees = self
            .bees
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .unwrap_or_default();

        let state_id = world.get_block_state_id(&self.position);
        let props = BeeNestLikeProperties::from_state_id(state_id);
        let offset = props.r#facing.to_offset();
        let spawn = Vector3::new(
            f64::from(self.position.0.x + offset.x) + 0.5,
            f64::from(self.position.0.y) + 0.5,
            f64::from(self.position.0.z + offset.z) + 0.5,
        );

        for entry in bees {
            let Some(mut bee) = StoredBee::from_nbt(&entry) else {
                continue;
            };
            // The hive is being destroyed: stay out a while. The stale `HivePos`
            // the stored NBT may still carry clears itself once the goal finds
            // the hive gone.
            StoredBee::strip_ignored_tags(&mut bee.entity_data);
            bee.entity_data
                .put_int("CannotEnterHiveTicks", Self::REENTER_DELAY_TICKS);

            let Some(entity) =
                crate::entity::r#type::load_entity_from_nbt(&bee.entity_data, spawn, world)
            else {
                continue;
            };
            world.spawn_entity(entity.clone());

            if let Some(mob) = entity.get_mob()
                && let Some(neutral) = mob.as_neutral()
            {
                neutral.set_persistent_anger_target(Some(player_uuid));
                let anger_ticks = rand::random_range(neutral.anger_duration());
                neutral.set_time_to_remain_angry(anger_ticks);
                let player_entity: Arc<dyn EntityBase> = player.clone();
                mob.set_mob_target(
                    Some(player_entity),
                    TargetReason::TargetAttackedNearbyEntity,
                );
            }
        }

        world.play_sound(
            Sound::BlockBeehiveExit,
            SoundCategory::Blocks,
            &self.position.to_f64(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::ai::test_support::world;
    use rocketmc_data::entity::EntityType;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn stores_and_releases_a_bee_in_daylight() -> TestResult {
        let folder = tempfile::tempdir()?;
        let world = world(&folder);
        let hive = BeehiveBlockEntity::new(BlockPos::new(0, 64, 0));

        let mut bee = NbtCompound::new();
        bee.put_string("id", "minecraft:bee".to_string());
        assert!(hive.try_enter_hive(&world, bee));
        assert_eq!(hive.bee_count(), 1);

        // A fresh world starts at time 0 (day) without rain, so after the
        // two-minute minimum stay the bee comes back out. (The world list is
        // empty in server-less test worlds - `spawn_entity` needs a server - so
        // the release is asserted through the hive state.)
        for _ in 0..2400 {
            hive.tick(&world);
        }
        world.level.shutdown().await;
        assert_eq!(hive.bee_count(), 0);
        Ok(())
    }

    #[tokio::test]
    async fn full_hives_reject_new_bees() -> TestResult {
        let folder = tempfile::tempdir()?;
        let world = world(&folder);
        let hive = BeehiveBlockEntity::new(BlockPos::new(0, 64, 0));

        for _ in 0..BeehiveBlockEntity::MAX_BEES {
            let mut bee = NbtCompound::new();
            bee.put_string("id", "minecraft:bee".to_string());
            assert!(hive.try_enter_hive(&world, bee));
        }
        let mut bee = NbtCompound::new();
        bee.put_string("id", "minecraft:bee".to_string());
        assert!(!hive.try_enter_hive(&world, bee));

        world.level.shutdown().await;
        assert_eq!(hive.bee_count(), BeehiveBlockEntity::MAX_BEES);
        Ok(())
    }
}
