use std::sync::Mutex;

use super::BlockEntity;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_nbt::tag::NbtTag;
use rocketmc_util::math::position::BlockPos;
use std::sync::Arc;

pub struct DecoratedPotBlockEntity {
    pub position: BlockPos,
    /// Four sherd item ids in vanilla `PotDecorations` order
    /// (back, left, right, front); `None` mirrors
    /// `PotDecorations.EMPTY` (all-brick pot).
    pub sherds: Mutex<Option<Vec<NbtTag>>>,
    pub item: Mutex<Option<ItemStack>>,
    /// Vanilla `RandomizableContainer` deferred loot table, e.g.
    /// `minecraft:pots/trial_chambers/corridor` from structure templates.
    /// Unpacked lazily on first container access (`getTheItem`).
    loot_table: Mutex<Option<String>>,
    loot_table_seed: i64,
}

impl BlockEntity for DecoratedPotBlockEntity {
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
        let sherds =
            parse_sherds_compound(nbt).or_else(|| nbt.get_list("sherds").map(<[_]>::to_vec));
        // Vanilla `RandomizableContainer.tryLoadLootTable`: a pending loot
        // table suppresses the saved `item` (the loot is rolled lazily on
        // first access instead).
        let loot_table_key = nbt.get_string("LootTable").map(str::to_string);
        let loot_table_seed = nbt.get_long("LootTableSeed").unwrap_or(0);
        let item = if loot_table_key.is_none() {
            nbt.get_compound("item")
                .and_then(ItemStack::read_item_stack)
        } else {
            None
        };
        Self {
            position,
            sherds: Mutex::new(sherds),
            item: Mutex::new(item),
            loot_table: Mutex::new(loot_table_key),
            loot_table_seed,
        }
    }

    fn write_nbt(&self, nbt: &mut NbtCompound) {
        self.write_shared_nbt(nbt);
    }

    fn take_loot_table(&self) -> Option<(String, i64)> {
        let mut guard = self
            .loot_table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.take().map(|key| (key, self.loot_table_seed))
    }

    fn has_loot_table(&self) -> bool {
        self.loot_table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    fn tick(&self, _world: &Arc<crate::world::World>) {}

    fn on_block_replaced(self: Arc<Self>, world: &Arc<crate::world::World>, position: &BlockPos) {
        // Vanilla `BlockEntity.preRemoveSideEffects` drops a container's
        // contents when its block is replaced; reading through
        // `getTheItem()` first unpacks the pending loot table.
        self.unpack_loot(world, position, None);
        if let Some(contained) = self.take_item() {
            world.drop_stack(position, contained);
        }
    }

    fn chunk_data_nbt(&self) -> Option<NbtCompound> {
        let mut nbt = NbtCompound::new();
        self.write_shared_nbt(&mut nbt);
        Some(nbt)
    }

    fn bedrock_block_actor_data(
        &self,
        _state_id: rocketmc_data::BlockStateId,
    ) -> Option<NbtCompound> {
        let sherds_guard = self.sherds.lock().ok();
        let sherds = sherds_guard.as_ref().and_then(|s| s.as_deref());
        Some(build_decorated_pot_actor(self.position, sherds))
    }

    fn collect_item_components(&self, stack: &mut ItemStack) {
        if let Ok(sherds) = self.sherds.lock()
            && let Some(sh) = sherds.as_ref()
        {
            let sherds_vec: Vec<std::borrow::Cow<'static, str>> = sh
                .iter()
                .filter_map(NbtTag::extract_string)
                .map(|s| std::borrow::Cow::Owned(s.to_string()))
                .collect();
            if !sherds_vec.is_empty() {
                stack.set_data_component(rocketmc_data::data_component_impl::PotDecorationsImpl {
                    sherds: sherds_vec,
                });
            }
        }
        if let Ok(item) = self.item.lock()
            && let Some(it) = item.as_ref()
            && !it.is_empty()
        {
            stack.set_data_component(rocketmc_data::data_component_impl::ContainerImpl {
                items: vec![(0, it.clone())],
            });
        }
    }

    fn apply_item_components(&self, stack: &ItemStack) {
        if let Some(decorations) =
            stack.get_data_component::<rocketmc_data::data_component_impl::PotDecorationsImpl>()
            && !decorations.sherds.is_empty()
        {
            let tags: Vec<NbtTag> = decorations
                .sherds
                .iter()
                .map(|s| NbtTag::String(s.to_string().into()))
                .collect();
            *self
                .sherds
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tags);
        }
        if let Some(container) =
            stack.get_data_component::<rocketmc_data::data_component_impl::ContainerImpl>()
            && let Some((_, it)) = container.items.first()
            && !it.is_empty()
        {
            *self
                .item
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(it.clone());
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

impl DecoratedPotBlockEntity {
    pub const ID: &'static str = "minecraft:decorated_pot";

    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            sherds: Mutex::new(None),
            item: Mutex::new(None),
            loot_table: Mutex::new(None),
            loot_table_seed: 0,
        }
    }

    /// Vanilla `RandomizableContainer.unpackLootTable`: rolls the deferred
    /// loot table into the pot's single slot. Vanilla's `LootTable.fill`
    /// places only the first stack in a one-slot container (the rest
    /// overflow with a warning), so only the first stack is kept.
    pub fn unpack_loot(
        &self,
        world: &crate::world::World,
        position: &BlockPos,
        player: Option<&crate::entity::player::Player>,
    ) {
        let Some((loot_key, seed)) = self.take_loot_table() else {
            return;
        };
        let Some(table) = crate::world::loot::get_loot_table(&loot_key) else {
            return;
        };

        if let Some(player) = player {
            player.trigger_advancement(
                crate::entity::player::advancement::trigger::AdvancementTrigger::PlayerGeneratesContainerLoot {
                    loot_table_id: loot_key.clone(),
                },
            );
        }

        let params = crate::world::loot::LootContextParameters {
            world: Some(world),
            position: Some(position.to_f64()),
            this_entity: player.map(|p| p as &dyn crate::entity::EntityBase),
            ..Default::default()
        };
        let items = crate::world::loot::generate_loot_from_handle(&table, seed, &params);
        if items.len() > 1 {
            tracing::warn!("Loot table {loot_key} overfilled the decorated pot at {position:?}");
        }

        let mut guard = self
            .item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = items.into_iter().next().filter(|stack| !stack.is_empty());
        drop(guard);

        // Vanilla `RandomizableContainer.unpackLootTable` works on the live
        // block entity, so the consumed `LootTable` is persisted at once.
        // Without the refresh, the stale pending-table NBT could survive a
        // save and re-roll the loot on the next load.
        if let Some(entity) = world.get_block_entity(position) {
            world.update_block_entity(&entity);
        }
    }

    pub fn get_item(&self) -> Option<ItemStack> {
        self.item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn take_item(&self) -> Option<ItemStack> {
        self.item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    pub fn try_insert_item(&self, stack: &mut ItemStack, count: u8) -> bool {
        let mut item_guard = self
            .item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(existing) = item_guard.as_mut() {
            if existing.item.id == stack.item.id {
                // Vanilla gates on the item's own max stack size, not a fixed 64.
                // Saturate so a count loaded from NBT above that limit cannot underflow.
                let space = existing
                    .get_max_stack_size()
                    .saturating_sub(existing.item_count);
                let add = count.min(space).min(stack.item_count);
                if add > 0 {
                    existing.item_count += add;
                    stack.item_count -= add;
                    return true;
                }
            }
            false
        } else {
            let insert_count = count.min(stack.item_count).min(stack.get_max_stack_size());
            let mut inserted = stack.clone();
            inserted.item_count = insert_count;
            *item_guard = Some(inserted);
            stack.item_count -= insert_count;
            true
        }
    }

    pub fn get_comparator_output(&self) -> u8 {
        self.item
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map_or(0, |item| {
                if item.item_count == 0 {
                    0
                } else {
                    // Vanilla scales by the item's own stack size, not a fixed 64.
                    // `try_insert_item` may hold more than one stack, so cap the ratio if full.
                    let max_count = f32::from(item.get_max_stack_size());
                    let filled = (f32::from(item.item_count) / max_count).min(1.0);
                    1 + (filled * 14.0).floor() as u8
                }
            })
    }

    /// Shared `write_nbt`/`chunk_data_nbt` body: sherds in the 26.3
    /// `PotDecorations.CODEC` compound form, then the deferred loot table
    /// or the contained item (vanilla `saveAdditional`).
    fn write_shared_nbt(&self, nbt: &mut NbtCompound) {
        if let Ok(sherds) = self.sherds.lock()
            && let Some(sh) = sherds.as_ref()
        {
            let mut compound = NbtCompound::new();
            for (side, index) in [("back", 0usize), ("left", 1), ("right", 2), ("front", 3)] {
                if let Some(tag) = sh.get(index) {
                    let mut side_nbt = NbtCompound::new();
                    match tag {
                        NbtTag::String(id) => {
                            side_nbt.put_string("id", id.to_string());
                        }
                        NbtTag::Compound(existing) => {
                            for (key, value) in &existing.child_tags {
                                side_nbt.child_tags.insert(key.clone(), value.clone());
                            }
                        }
                        _ => side_nbt.put_string("id", "minecraft:brick".to_string()),
                    }
                    compound.put_compound(side, side_nbt);
                }
            }
            if !compound.child_tags.is_empty() {
                nbt.put_compound("sherds", compound);
            }
        }

        let loot_table_key = self
            .loot_table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(key) = loot_table_key {
            nbt.put_string("LootTable", key);
            if self.loot_table_seed != 0 {
                nbt.put_long("LootTableSeed", self.loot_table_seed);
            }
        } else if let Ok(item) = self.item.lock()
            && let Some(it) = item.as_ref()
        {
            let mut it_nbt = NbtCompound::new();
            it.write_item_stack(&mut it_nbt);
            nbt.put_compound("item", it_nbt);
        }
    }
}

/// Reads the 26.3 `sherds` compound (`{back, left, right, front}` of
/// optional item templates) into the internal back/left/right/front order.
/// A missing side renders as brick, exactly like vanilla
/// `PotDecorations` with an empty side; an all-empty compound is
/// `PotDecorations.EMPTY`.
fn parse_sherds_compound(nbt: &NbtCompound) -> Option<Vec<NbtTag>> {
    let compound = nbt.get_compound("sherds")?;
    const SIDES: [&str; 4] = ["back", "left", "right", "front"];
    let mut sherds: [Option<NbtTag>; 4] = [None, None, None, None];
    for (index, side) in SIDES.iter().enumerate() {
        let Some(value) = compound.child_tags.get(*side) else {
            continue;
        };
        let sherd = match value {
            // Plain item id template (what the structure templates write).
            NbtTag::String(id) => Some(NbtTag::String(id.clone())),
            // Full `ItemStackTemplate` compound: read the `id` field.
            NbtTag::Compound(inner) => inner
                .get_string("id")
                .map(|id| NbtTag::String(id.to_string().into())),
            _ => None,
        };
        sherds[index] = sherd;
    }
    if sherds.iter().all(Option::is_none) {
        return None;
    }
    let filled: Vec<NbtTag> = sherds
        .into_iter()
        .map(|side| side.unwrap_or_else(|| NbtTag::String("minecraft:brick".into())))
        .collect();
    Some(filled)
}

/// Builds the Bedrock block-actor NBT for decorated pots.
#[must_use]
pub fn build_decorated_pot_actor(position: BlockPos, sherds: Option<&[NbtTag]>) -> NbtCompound {
    let default_brick = NbtTag::String("minecraft:brick".into());
    let sherd_tags = if let Some(tags) = sherds
        && tags.len() >= 4
    {
        tags.iter().take(4).cloned().collect()
    } else {
        vec![
            default_brick.clone(),
            default_brick.clone(),
            default_brick.clone(),
            default_brick,
        ]
    };

    super::bedrock::BedrockBlockActorBuilder::new("DecoratedPot", position)
        .put_list("sherds", sherd_tags)
        .finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decorated_pot_actor_builder() {
        let pos = BlockPos::new(2, 64, 2);
        let sherds = vec![
            NbtTag::String("minecraft:archer_pottery_sherd".into()),
            NbtTag::String("minecraft:brick".into()),
            NbtTag::String("minecraft:prize_pottery_sherd".into()),
            NbtTag::String("minecraft:miner_pottery_sherd".into()),
        ];
        let nbt = build_decorated_pot_actor(pos, Some(&sherds));
        assert_eq!(nbt.get_string("id"), Some("DecoratedPot"));
        let list = nbt.get_list("sherds").expect("sherds missing");
        assert_eq!(list.len(), 4);
        assert_eq!(
            list[0].extract_string(),
            Some("minecraft:archer_pottery_sherd")
        );
        assert_eq!(list[1].extract_string(), Some("minecraft:brick"));
    }

    #[test]
    fn trial_chamber_sherds_compound_parses() {
        // 26.3 template format: sherds is a compound of {back,left,right,front}
        // item templates, and the pot carries a deferred loot table.
        let mut nbt = NbtCompound::new();
        let mut sherds = NbtCompound::new();
        let mut back = NbtCompound::new();
        back.put_string("id", "minecraft:scrape_pottery_sherd".to_string());
        let mut brick = NbtCompound::new();
        brick.put_string("id", "minecraft:brick".to_string());
        sherds.put_compound("back", back.clone());
        sherds.put_compound("front", brick.clone());
        sherds.put_compound("right", brick.clone());
        sherds.put_compound("left", brick);
        nbt.put_compound("sherds", sherds);
        nbt.put_string(
            "LootTable",
            "minecraft:pots/trial_chambers/corridor".to_string(),
        );
        nbt.put_long("LootTableSeed", 42);

        let parsed = parse_sherds_compound(&nbt).expect("sherds must parse");
        assert_eq!(parsed.len(), 4);
        assert_eq!(
            parsed[0].extract_string(),
            Some("minecraft:scrape_pottery_sherd")
        );
        assert_eq!(parsed[1].extract_string(), Some("minecraft:brick"));
        assert_eq!(parsed[2].extract_string(), Some("minecraft:brick"));
        assert_eq!(parsed[3].extract_string(), Some("minecraft:brick"));

        let entity = DecoratedPotBlockEntity::from_nbt(&nbt, BlockPos::new(1, 64, 1));
        assert!(entity.has_loot_table());
        assert_eq!(
            entity.take_loot_table(),
            Some(("minecraft:pots/trial_chambers/corridor".to_string(), 42))
        );
        // A pending loot table suppresses the saved item.
        assert!(entity.get_item().is_none());
    }

    #[test]
    fn round_trip_sherds_compound() {
        let mut nbt = NbtCompound::new();
        let mut sherds = NbtCompound::new();
        for side in ["back", "left", "right", "front"] {
            let mut entry = NbtCompound::new();
            entry.put_string("id", "minecraft:flow_pottery_sherd".to_string());
            sherds.put_compound(side, entry);
        }
        nbt.put_compound("sherds", sherds);

        let entity = DecoratedPotBlockEntity::from_nbt(&nbt, BlockPos::new(5, 64, 5));
        let mut written = NbtCompound::new();
        entity.write_nbt(&mut written);
        let round = parse_sherds_compound(&written).expect("round trip");
        assert_eq!(round.len(), 4);
        for tag in round {
            assert_eq!(tag.extract_string(), Some("minecraft:flow_pottery_sherd"));
        }
    }
}
