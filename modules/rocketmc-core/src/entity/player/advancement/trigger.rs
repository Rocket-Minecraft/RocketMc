use crate::entity::player::Player;
use crate::entity::player::advancement::PlayerAdvancement;
use crate::entity::player::advancement::predicate::{self, CriterionConditions};
use rocketmc_util::math::position::BlockPos;

/// Vanilla entity data components exposed as `(component key, value)` pairs
/// for entity predicates (`minecraft:components`). Only string-valued
/// variant components are collected, through the entity's `get_component`
/// hook (vanilla `EntityPredicate.components`).
pub(crate) fn entity_variant_components(
    entity: &dyn crate::entity::EntityBase,
) -> Vec<(String, String)> {
    use rocketmc_data::data_component::DataComponent;
    use rocketmc_nbt::tag::NbtTag;

    const VARIANT_COMPONENTS: &[DataComponent] = &[
        DataComponent::VillagerVariant,
        DataComponent::WolfVariant,
        DataComponent::WolfSoundVariant,
        DataComponent::WolfCollar,
        DataComponent::FoxVariant,
        DataComponent::SalmonSize,
        DataComponent::ParrotVariant,
        DataComponent::TropicalFishPattern,
        DataComponent::TropicalFishBaseColor,
        DataComponent::TropicalFishPatternColor,
        DataComponent::MooshroomVariant,
        DataComponent::RabbitVariant,
        DataComponent::PigVariant,
        DataComponent::PigSoundVariant,
        DataComponent::CowVariant,
        DataComponent::CowSoundVariant,
        DataComponent::ChickenVariant,
        DataComponent::ChickenSoundVariant,
        DataComponent::ZombieNautilusVariant,
        DataComponent::FrogVariant,
        DataComponent::HorseVariant,
        DataComponent::PaintingVariant,
        DataComponent::LlamaVariant,
        DataComponent::AxolotlVariant,
        DataComponent::CatVariant,
        DataComponent::CatSoundVariant,
        DataComponent::CatCollar,
        DataComponent::SheepColor,
        DataComponent::ShulkerColor,
    ];

    let mut variants = Vec::new();
    for component in VARIANT_COMPONENTS {
        if let Some(value) = entity.get_component(*component)
            && let NbtTag::String(value) = value.write_data()
        {
            variants.push(((*component).to_name().to_string(), value.to_string()));
        }
    }
    variants
}

#[derive(Debug, Clone)]
pub enum AdvancementTrigger {
    /// Vanilla `inventory_changed`: the stack that changed (vanilla fires
    /// per slot change from the container listener).
    InventoryChanged {
        changed_stack: Option<(String, u32)>,
    },
    PlayerKilledEntity {
        entity_type_resource: String,
        /// Horizontal distance between the victim and the player at the kill.
        distance: Option<f64>,
        /// Whether the killing blow was a projectile damage type.
        killing_blow_is_projectile: bool,
        /// Resource name of the killing blow's direct entity
        /// (e.g. `minecraft:fireball`), when one exists.
        killing_blow_direct_entity: Option<String>,
        /// The victim's position and dimension (vanilla evaluates the
        /// entity predicate against the victim entity, including its
        /// location, e.g. `nether/uneasy_alliance`'s Overworld check).
        victim_location: Option<predicate::EntityLocationSnapshot>,
    },
    /// Vanilla `minecraft:killed_by_arrow`, fired from the projectile that
    /// killed the victims: the distinct entity types it killed, and the
    /// weapon item it was fired from.
    KilledByArrow {
        victims: Vec<&'static str>,
        fired_from_weapon: Option<String>,
    },
    EnterDimension {
        from: Option<String>,
        dimension: String,
    },
    SleptInBed,
    ConsumeItem {
        item_id: String,
    },
    PlacedBlock {
        block_id: String,
    },
    EnterBlock {
        block_id: String,
    },
    FishedItem {
        item_id: String,
    },
    DeflectedDamage,
    PlayerKilled {
        /// Resource name of the entity holding the kill credit, when one
        /// exists (vanilla only fires `entity_killed_player` through
        /// `Entity.awardKillScore` when a killer is attributed).
        killer_entity_type: Option<String>,
    },
    BredAnimal {
        parent_type: String,
    },
    LaunchedEyeOfEnder,
    GlowedSign {
        block_id: String,
    },
    /// Vanilla `player_hurt_entity`: the player dealt damage to any entity,
    /// melee or projectile.
    PlayerHurtEntity {
        is_projectile: bool,
        dealt: f32,
        /// Resource name of the entity that directly dealt the damage
        /// (the arrow / trident for projectile hits, the attacker for melee).
        direct_entity: Option<String>,
        /// Whether the hit was a mace smash attack (`#minecraft:mace_smash`).
        mace_smash: bool,
    },
    Bullseye {
        /// Redstone signal strength produced by the projectile hit
        /// (15 only for the exact centre of the target block).
        signal_strength: i32,
        /// Horizontal distance between the player and the projectile at
        /// the moment of the hit.
        distance: f64,
    },
    CuredZombieVillager,
    TradedWithVillager,
    AllayDropItemOnBlock {
        block_id: String,
        item_id: String,
    },
    ThrownItemPickedUpByPlayer {
        thrower_type: String,
    },
    Location,
    ItemUsedOnBlock {
        block_id: String,
        item_id: String,
        state: Option<(String, String)>,
        smokey: Option<bool>,
        biome: Option<String>,
    },
    DefaultBlockUse {
        block_id: String,
        state: Option<(String, String)>,
        smokey: Option<bool>,
        biome: Option<String>,
    },
    TameAnimal {
        entity_type: String,
        /// The tamed entity's string-valued data components as
        /// `(component key, value)` pairs (wolf/cat variants).
        variants: Vec<(String, String)>,
    },
    FilledBucket {
        item_id: String,
    },
    UsingItem {
        item_id: String,
        looking_at: Option<String>,
    },
    ConstructBeacon {
        level: i32,
    },
    SlideDownBlock {
        block_id: String,
    },
    RecipeCrafted {
        recipe_id: String,
        /// Item ids consumed by the craft (vanilla passes the used items to
        /// `RecipeCraftedTrigger`).
        ingredients: Vec<String>,
    },
    RecipeUnlocked {
        recipe_id: String,
    },
    PlayerGeneratesContainerLoot {
        loot_table_id: String,
    },
    EnchantedItem {
        levels: i32,
    },
    BrewedPotion,
    ItemDurabilityChanged {
        item_id: String,
        vehicle_type: Option<String>,
    },
    /// Vanilla `minecraft:levitation`: where the levitation effect started
    /// and how many ticks ago (fired every tick while levitating).
    Levitation {
        start: (f64, f64, f64),
        duration: i64,
    },
    /// Vanilla `minecraft:fall_from_height` (26.3 `DistanceTrigger`): where
    /// the fall started (vanilla `startingToFallPosition`, fired from
    /// `resetFallDistance`).
    FallFromHeight {
        start: (f64, f64, f64),
    },
    FallAfterExplosion {
        distance_y: f64,
        cause: String,
    },
    /// Vanilla `minecraft:nether_travel` (26.3 `DistanceTrigger`): the
    /// Overworld portal position the player entered the Nether through.
    NetherTravel {
        entry: (f64, f64, f64),
    },
    RideEntityInLava {
        start: (f64, f64, f64),
        dimension: String,
        vehicle_type: Option<String>,
    },
    ShotCrossbow {
        item_id: String,
    },
    AvoidVibration,
    BeeNestDestroyed {
        block_id: String,
        num_bees_inside: i32,
    },
    ChanneledLightning {
        victim_type: String,
    },
    LightningStrike {
        bystander_type: Option<String>,
        blocks_set_on_fire: i32,
        distance: f64,
    },
    KillMobNearSculkCatalyst,
    HeroOfTheVillage,
    PlayerInteractedWithEntity {
        entity_type: String,
        item_id: String,
        is_baby: bool,
        player_wearing_safe_armor: bool,
        /// The interacted entity's string-valued data components as
        /// `(component key, value)` pairs (frog variants).
        variants: Vec<(String, String)>,
        /// The interacted entity's body equipment as `(item, damage)`,
        /// evaluated after the interaction (wolf armor repair).
        body_item: Option<(String, i64)>,
    },
    ThrownItemPickedUpByEntity {
        entity_type: String,
        item_id: String,
        is_baby: bool,
        player_wearing_safe_armor: bool,
    },
    PlayerShearedEquipment {
        entity_type: String,
        item_id: String,
    },
    StartedRiding {
        vehicle_type: Option<String>,
        passenger_type: Option<String>,
    },
    SummonedEntity {
        entity_type: String,
    },
    CrafterRecipeCrafted {
        recipe_id: String,
    },
    /// Vanilla `minecraft:effects_changed` (fired on effect add/update with
    /// the source entity, on removal without one).
    EffectsChanged {
        source: Option<String>,
    },
    SpearMobs {
        count: i32,
    },
    UsedTotem {
        item_id: String,
    },
    Tick,
}

impl Player {
    /// Evaluates any active criteria listeners for the given trigger type against the provided predicate.
    pub fn trigger_criterion_event(
        &self,
        trigger_type: &str,
        predicate_matcher: impl Fn(&CriterionConditions) -> bool,
    ) {
        let to_finish = {
            let Ok(mut adv) = self.advancements.try_lock() else {
                return;
            };

            let Some(listeners) = adv.active_listeners.get(trigger_type) else {
                return;
            };

            if listeners.is_empty() {
                return;
            }

            let mut matched = Vec::new();
            for listener in listeners {
                if predicate_matcher(&listener.conditions) {
                    matched.push((listener.advancement, listener.criterion));
                }
            }

            if matched.is_empty() {
                return;
            }

            let Some(player) = adv.player.upgrade() else {
                return;
            };

            let mut awards = Vec::with_capacity(matched.len());
            for (advancement, criterion) in matched {
                let award = adv.award(advancement, criterion);
                if award.completed {
                    awards.push((player.clone(), advancement, award));
                }
            }
            awards
        };

        for (player, advancement, award) in to_finish {
            PlayerAdvancement::finish_award(&player, advancement, award);
        }
    }

    /// Evaluates data-driven advancement triggers for the player.
    #[expect(
        clippy::too_many_lines,
        reason = "dispatching all advancement triggers"
    )]
    pub fn trigger_advancement(&self, trigger: AdvancementTrigger) {
        match trigger {
            AdvancementTrigger::InventoryChanged { changed_stack } => {
                let mut inventory_items: Vec<predicate::InventoryItemSnapshot<'_>> = Vec::new();
                let mut slots_full = 0;
                let mut slots_empty = 0;
                let mut slots_occupied = 0;
                // Vanilla `InventoryChangeTrigger` matches a single item
                // predicate against the changed stack.
                let changed: Option<predicate::InventoryItemSnapshot<'_>> = changed_stack
                    .as_ref()
                    .map(|(key, count)| (key.as_str(), *count, &[][..]));

                // Vanilla `InventoryChangeTrigger.trigger` counts the whole
                // player inventory: 36 storage slots plus the 4 armor and 1
                // off-hand equipment slots, with "full" based on each stack's
                // own max stack size.
                if let Ok(main_inv) = self.inventory.main_inventory.try_read() {
                    for stack in main_inv.iter() {
                        if stack.is_empty() {
                            slots_empty += 1;
                        } else {
                            slots_occupied += 1;
                            if u32::from(stack.item_count) >= u32::from(stack.get_max_stack_size())
                            {
                                slots_full += 1;
                            }
                            inventory_items.push((
                                stack.item.registry_key,
                                u32::from(stack.item_count),
                                &[],
                            ));
                        }
                    }
                }
                if let Ok(equipment) = self.inventory.entity_equipment.try_lock() {
                    for slot in [
                        rocketmc_data::data_component_impl::EquipmentSlot::HEAD,
                        rocketmc_data::data_component_impl::EquipmentSlot::CHEST,
                        rocketmc_data::data_component_impl::EquipmentSlot::LEGS,
                        rocketmc_data::data_component_impl::EquipmentSlot::FEET,
                        rocketmc_data::data_component_impl::EquipmentSlot::OFF_HAND,
                    ] {
                        let stack = equipment.equipment.get(&slot);
                        match stack {
                            Some(stack) if !stack.is_empty() => {
                                slots_occupied += 1;
                                if u32::from(stack.item_count)
                                    >= u32::from(stack.get_max_stack_size())
                                {
                                    slots_full += 1;
                                }
                                inventory_items.push((
                                    stack.item.registry_key,
                                    u32::from(stack.item_count),
                                    &[],
                                ));
                            }
                            _ => slots_empty += 1,
                        }
                    }
                }

                self.trigger_criterion_event("minecraft:inventory_changed", |cond| match cond {
                    CriterionConditions::InventoryChanged(pred) => pred.matches(
                        &inventory_items,
                        slots_full,
                        slots_empty,
                        slots_occupied,
                        changed,
                    ),
                    _ => false,
                });
            }

            AdvancementTrigger::Location => {
                let pos = self.position();
                let block_pos = BlockPos::new(
                    pos.x.floor() as i32,
                    pos.y.floor() as i32,
                    pos.z.floor() as i32,
                );
                let world = self.world();
                let biome = world.get_biome(&block_pos).registry_id;
                let dimension = world.dimension.minecraft_name;
                let step_pos = BlockPos::new(block_pos.0.x, block_pos.0.y - 1, block_pos.0.z);
                let step_block = Some(
                    rocketmc_data::Block::from_state_id(world.get_block_state(&step_pos).id).name,
                );
                let current_block =
                    rocketmc_data::Block::from_state_id(world.get_block_state(&block_pos).id).name;
                let stepping_block = if current_block == "powder_snow" {
                    Some("powder_snow")
                } else {
                    step_block
                };
                let feet_item = self
                    .living_entity
                    .entity_equipment
                    .try_lock()
                    .ok()
                    .and_then(|guard| {
                        guard
                            .equipment
                            .get(&rocketmc_data::data_component_impl::EquipmentSlot::FEET)
                            .filter(|stack| !stack.is_empty())
                            .map(|stack| stack.item.registry_key.to_string())
                    });

                // Vanilla `LocationPredicate.structures`: any of the listed
                // structures must have a piece at the position
                // (`getStructureWithPieceAt`). The starts are recomputed from
                // the deterministic generator and memoized, exactly like the
                // reference data vanilla stores per chunk.
                let world_gen = world.level.world_gen.load_full();
                let structure_at = |structure: &str| {
                    rocketmc_data::structures::StructureKeys::from_name(
                        structure.trim_start_matches("minecraft:"),
                    )
                    .is_some_and(|key| {
                        rocketmc_world::generation::generator::structure_finder::structure_at_position(
                            block_pos,
                            &[key],
                            &world_gen,
                        )
                    })
                };

                self.trigger_criterion_event("minecraft:location", |cond| match cond {
                    CriterionConditions::Location(pred) => pred.matches(
                        (pos.x, pos.y, pos.z),
                        Some(biome),
                        Some(dimension),
                        step_block,
                        None,
                        None,
                        stepping_block,
                        feet_item.as_deref(),
                        &structure_at,
                    ),
                    _ => false,
                });
            }

            AdvancementTrigger::PlayerKilledEntity {
                entity_type_resource,
                distance,
                killing_blow_is_projectile,
                killing_blow_direct_entity,
                victim_location,
            } => {
                self.trigger_criterion_event("minecraft:player_killed_entity", |cond| match cond {
                    CriterionConditions::PlayerKilledEntity {
                        entity,
                        killing_blow,
                    } => {
                        entity.matches(&entity_type_resource, distance, None, victim_location)
                            && killing_blow.as_ref().is_none_or(|kb| {
                                kb.matches(
                                    killing_blow_is_projectile,
                                    killing_blow_direct_entity.as_deref(),
                                )
                            })
                    }
                    // Bundled criteria with empty conditions (adventure/root)
                    // map to `Tick`; they match any kill.
                    CriterionConditions::Tick => true,
                    _ => false,
                });
            }

            AdvancementTrigger::KilledByArrow {
                victims,
                fired_from_weapon,
            } => {
                // Vanilla `KilledByArrowTrigger.trigger`: the unique entity
                // types are the distinct victim types killed by this
                // projectile.
                let unique_entity_types = victims
                    .iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len();
                self.trigger_criterion_event("minecraft:killed_by_arrow", |cond| match cond {
                    CriterionConditions::KilledByArrow(pred) => {
                        pred.matches(unique_entity_types, &victims, fired_from_weapon.as_deref())
                    }
                    CriterionConditions::Tick => true,
                    _ => false,
                });
            }

            AdvancementTrigger::EnterDimension { from, dimension } => {
                self.trigger_criterion_event("minecraft:changed_dimension", |cond| match cond {
                    CriterionConditions::ChangedDimension(pred) => {
                        pred.matches(from.as_deref(), &dimension)
                    }
                    CriterionConditions::Tick => true,
                    _ => false,
                });
            }

            AdvancementTrigger::SleptInBed => {
                self.trigger_criterion_event("minecraft:slept_in_bed", |_cond| true);
            }

            AdvancementTrigger::ConsumeItem { item_id } => {
                self.trigger_criterion_event("minecraft:consume_item", |cond| match cond {
                    CriterionConditions::ConsumeItem(pred) => pred.matches(&item_id, 1, &[]),
                    // Bundled criteria with empty conditions (husbandry/root)
                    // map to `Tick`; they match any consumption.
                    CriterionConditions::Tick => true,
                    _ => false,
                });
            }

            AdvancementTrigger::PlacedBlock { block_id } => {
                self.trigger_criterion_event("minecraft:placed_block", |cond| match cond {
                    CriterionConditions::PlacedBlock(pred) => pred.matches(&block_id, None),
                    _ => false,
                });
            }

            AdvancementTrigger::EnterBlock { block_id } => {
                self.trigger_criterion_event("minecraft:enter_block", |cond| match cond {
                    CriterionConditions::EnterBlock(pred) => {
                        pred.matches(rocketmc_data::tag::RegistryKey::Block, &block_id)
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::FishedItem { item_id } => {
                self.trigger_criterion_event("minecraft:fishing_rod_hooked", |cond| match cond {
                    CriterionConditions::FishingRodHooked(pred) => pred.matches(&item_id, 1, &[]),
                    _ => false,
                });
            }

            AdvancementTrigger::DeflectedDamage => {
                self.trigger_criterion_event("minecraft:entity_hurt_player", |cond| match cond {
                    CriterionConditions::EntityHurtPlayer(pred) => pred.matches(true, true, None),
                    _ => false,
                });
            }

            AdvancementTrigger::PlayerKilled { killer_entity_type } => {
                // Vanilla fires `entity_killed_player` through
                // `Entity.awardKillScore`, which only runs when a killer
                // is attributed; the entity predicate is tested against
                // that killer.
                self.trigger_criterion_event("minecraft:entity_killed_player", |cond| match cond {
                    CriterionConditions::EntityKilledPlayer { entity } => {
                        killer_entity_type.is_some()
                            && entity.as_ref().is_none_or(|e| {
                                killer_entity_type
                                    .as_deref()
                                    .is_some_and(|killer| e.matches(killer, None, None, None))
                            })
                    }
                    CriterionConditions::Tick => true,
                    _ => false,
                });
            }

            AdvancementTrigger::BredAnimal { parent_type } => {
                self.trigger_criterion_event("minecraft:bred_animals", |cond| match cond {
                    CriterionConditions::BredAnimals(pred) => pred.matches(&parent_type),
                    // Bundled criteria with empty conditions (husbandry/breed_an_animal)
                    // map to `Tick`; they match any breeding.
                    CriterionConditions::Tick => true,
                    _ => false,
                });
            }

            AdvancementTrigger::LaunchedEyeOfEnder => {
                self.trigger_criterion_event("minecraft:used_ender_eye", |_cond| true);
            }

            AdvancementTrigger::GlowedSign { block_id } => {
                self.trigger_criterion_event("minecraft:item_used_on_block", |cond| match cond {
                    CriterionConditions::ItemUsedOnBlock(pred) => {
                        pred.matches(&block_id, "minecraft:glow_ink_sac", None, None, None)
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::PlayerHurtEntity {
                is_projectile,
                dealt,
                direct_entity,
                mace_smash,
            } => {
                self.trigger_criterion_event("minecraft:player_hurt_entity", |cond| match cond {
                    CriterionConditions::PlayerHurtEntity(pred) => pred.matches_source(
                        false,
                        is_projectile,
                        Some(f64::from(dealt)),
                        direct_entity.as_deref(),
                        mace_smash,
                    ),
                    _ => false,
                });
            }

            AdvancementTrigger::Bullseye {
                signal_strength,
                distance,
            } => {
                self.trigger_criterion_event("minecraft:target_hit", |cond| match cond {
                    CriterionConditions::TargetHit(pred) => {
                        pred.matches(signal_strength, Some(distance))
                    }
                    CriterionConditions::Tick => true,
                    _ => false,
                });
            }

            AdvancementTrigger::CuredZombieVillager => {
                self.trigger_criterion_event("minecraft:cured_zombie_villager", |_cond| true);
            }

            AdvancementTrigger::TradedWithVillager => {
                // Vanilla `TradeTrigger` evaluates the `player` predicate;
                // `adventure/trade_at_world_height` needs the player at
                // Y >= 319, every other trade criterion has no predicate.
                let player_y = self.position().y;
                self.trigger_criterion_event("minecraft:villager_trade", |cond| match cond {
                    CriterionConditions::VillagerTrade { player_y_min } => {
                        player_y_min.is_none_or(|min| player_y >= min)
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::AllayDropItemOnBlock { block_id, item_id } => {
                self.trigger_criterion_event(
                    "minecraft:allay_drop_item_on_block",
                    |cond| match cond {
                        CriterionConditions::AllayDropItemOnBlock(pred) => {
                            pred.matches(&block_id, &item_id, None, None, None)
                        }
                        _ => false,
                    },
                );
            }

            AdvancementTrigger::ThrownItemPickedUpByPlayer { thrower_type } => {
                self.trigger_criterion_event("minecraft:thrown_item_picked_up_by_player", |cond| {
                    match cond {
                        CriterionConditions::ThrownItemPickedUpByPlayer(pred) => {
                            pred.matches(&thrower_type, None, None, None)
                        }
                        _ => false,
                    }
                });
            }

            AdvancementTrigger::ItemUsedOnBlock {
                block_id,
                item_id,
                state,
                smokey,
                biome,
            } => {
                self.trigger_criterion_event("minecraft:item_used_on_block", |cond| match cond {
                    CriterionConditions::ItemUsedOnBlock(pred) => pred.matches(
                        &block_id,
                        &item_id,
                        state.as_ref().map(|(k, v)| (k.as_str(), v.as_str())),
                        smokey,
                        biome.as_deref(),
                    ),
                    _ => false,
                });
            }

            AdvancementTrigger::DefaultBlockUse {
                block_id,
                state,
                smokey,
                biome,
            } => {
                // Vanilla `DefaultBlockInteractionTrigger` has no item predicate,
                // so the item matcher is always empty here.
                self.trigger_criterion_event("minecraft:default_block_use", |cond| match cond {
                    CriterionConditions::DefaultBlockUse(pred) => pred.matches(
                        &block_id,
                        "",
                        state.as_ref().map(|(k, v)| (k.as_str(), v.as_str())),
                        smokey,
                        biome.as_deref(),
                    ),
                    _ => false,
                });
            }

            AdvancementTrigger::TameAnimal {
                entity_type,
                variants,
            } => {
                self.trigger_criterion_event("minecraft:tame_animal", |cond| match cond {
                    CriterionConditions::TameAnimal(pred) => {
                        pred.matches(&entity_type, None, None, None)
                            && pred.matches_component_variants(&variants)
                    }
                    // Bundled criteria with empty conditions (husbandry/tame_an_animal)
                    // map to `Tick`; they match any taming.
                    CriterionConditions::Tick => true,
                    _ => false,
                });
            }

            AdvancementTrigger::FilledBucket { item_id } => {
                self.trigger_criterion_event("minecraft:filled_bucket", |cond| match cond {
                    CriterionConditions::FilledBucket(pred) => pred.matches(&item_id, 1, &[]),
                    _ => false,
                });
            }

            AdvancementTrigger::UsingItem {
                item_id,
                looking_at,
            } => {
                self.trigger_criterion_event("minecraft:using_item", |cond| match cond {
                    CriterionConditions::UsingItem {
                        item,
                        looking_at: exp_look,
                    } => {
                        if !item.matches(&item_id, 1, &[]) {
                            return false;
                        }
                        if let Some(expected) = exp_look {
                            let Some(actual) = looking_at.as_deref() else {
                                return false;
                            };
                            if !expected
                                .matches(rocketmc_data::tag::RegistryKey::EntityType, actual)
                            {
                                return false;
                            }
                        }
                        true
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::ConstructBeacon { level } => {
                self.trigger_criterion_event("minecraft:construct_beacon", |cond| match cond {
                    CriterionConditions::ConstructBeacon(pred) => pred.matches(level),
                    _ => false,
                });
            }

            AdvancementTrigger::SlideDownBlock { block_id } => {
                self.trigger_criterion_event("minecraft:slide_down_block", |cond| match cond {
                    CriterionConditions::SlideDownBlock(pred) => {
                        pred.matches(rocketmc_data::tag::RegistryKey::Block, &block_id)
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::RecipeCrafted {
                recipe_id,
                ingredients,
            } => {
                let used: Vec<&str> = ingredients.iter().map(String::as_str).collect();
                self.trigger_criterion_event("minecraft:recipe_crafted", |cond| match cond {
                    CriterionConditions::RecipeCrafted(pred) => pred.matches(&recipe_id, &used),
                    _ => false,
                });
            }

            AdvancementTrigger::RecipeUnlocked { recipe_id } => {
                self.trigger_criterion_event("minecraft:recipe_unlocked", |cond| match cond {
                    CriterionConditions::RecipeUnlocked(pred) => pred.matches(&recipe_id, &[]),
                    _ => false,
                });
            }

            AdvancementTrigger::PlayerGeneratesContainerLoot { loot_table_id } => {
                self.trigger_criterion_event("minecraft:player_generates_container_loot", |cond| {
                    match cond {
                        CriterionConditions::PlayerGeneratesContainerLoot(lt) => {
                            predicate::matches_id(lt, &loot_table_id)
                        }
                        _ => false,
                    }
                });
            }

            AdvancementTrigger::EnchantedItem { .. } => {
                self.trigger_criterion_event("minecraft:enchanted_item", |_cond| true);
            }

            AdvancementTrigger::BrewedPotion => {
                self.trigger_criterion_event("minecraft:brewed_potion", |_cond| true);
            }

            AdvancementTrigger::ItemDurabilityChanged {
                item_id,
                vehicle_type,
            } => {
                self.trigger_criterion_event(
                    "minecraft:item_durability_changed",
                    |cond| match cond {
                        CriterionConditions::ItemDurabilityChanged {
                            item,
                            vehicle_type: exp_vt,
                        } => {
                            if !item.matches(&item_id, 1, &[]) {
                                return false;
                            }
                            if let Some(expected) = exp_vt {
                                let Some(actual) = vehicle_type.as_deref() else {
                                    return false;
                                };
                                if !expected
                                    .matches(rocketmc_data::tag::RegistryKey::EntityType, actual)
                                {
                                    return false;
                                }
                            }
                            true
                        }
                        _ => false,
                    },
                );
            }

            AdvancementTrigger::Levitation { start, duration } => {
                // Vanilla `LevitationTrigger`: the distance predicate between
                // the levitation start position and the player, plus the
                // duration (ticks since the effect started).
                let pos = self.position();
                self.trigger_criterion_event("minecraft:levitation", |cond| match cond {
                    CriterionConditions::Levitation {
                        distance,
                        duration: dur,
                    } => {
                        distance.as_ref().is_none_or(|d| {
                            d.matches(start.0, start.1, start.2, pos.x, pos.y, pos.z)
                        }) && dur.as_ref().is_none_or(|b| b.matches(duration))
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::FallFromHeight { start } => {
                // Vanilla 26.3 `DistanceTrigger`: `start_position` must match
                // the fall start, `player` the landing position, and `distance`
                // the predicate between the two.
                let pos = self.position();
                let world = self.world();
                let dimension = world.dimension.minecraft_name;
                let no_structure = &|_structure: &str| false;
                self.trigger_criterion_event("minecraft:fall_from_height", |cond| match cond {
                    CriterionConditions::FallFromHeight {
                        start_position,
                        player_location,
                        distance,
                    } => {
                        start_position.as_ref().is_none_or(|sp| {
                            sp.matches(
                                start,
                                None,
                                Some(dimension),
                                None,
                                None,
                                None,
                                None,
                                None,
                                no_structure,
                            )
                        }) && player_location.as_ref().is_none_or(|pl| {
                            pl.matches(
                                (pos.x, pos.y, pos.z),
                                None,
                                Some(dimension),
                                None,
                                None,
                                None,
                                None,
                                None,
                                no_structure,
                            )
                        }) && distance.as_ref().is_none_or(|d| {
                            d.matches(start.0, start.1, start.2, pos.x, pos.y, pos.z)
                        })
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::FallAfterExplosion { distance_y, cause } => {
                self.trigger_criterion_event("minecraft:fall_after_explosion", |cond| match cond {
                    CriterionConditions::FallAfterExplosion {
                        distance_y: Some(bounds),
                        cause_entity,
                    } => {
                        bounds.matches(distance_y)
                            && cause_entity
                                .as_ref()
                                .is_none_or(|c| predicate::matches_id(c, &cause))
                    }
                    CriterionConditions::FallAfterExplosion {
                        distance_y: None,
                        cause_entity,
                    } => cause_entity
                        .as_ref()
                        .is_none_or(|c| predicate::matches_id(c, &cause)),
                    _ => false,
                });
            }

            AdvancementTrigger::NetherTravel { entry } => {
                // Vanilla `DistanceTrigger`: the distance predicate between
                // the Overworld portal entered and the current position.
                let pos = self.position();
                self.trigger_criterion_event("minecraft:nether_travel", |cond| match cond {
                    CriterionConditions::NetherTravel { distance } => distance
                        .as_ref()
                        .is_none_or(|d| d.matches(entry.0, entry.1, entry.2, pos.x, pos.y, pos.z)),
                    _ => false,
                });
            }

            AdvancementTrigger::RideEntityInLava {
                start,
                dimension,
                vehicle_type,
            } => {
                let pos = self.position();
                self.trigger_criterion_event("minecraft:ride_entity_in_lava", |cond| match cond {
                    CriterionConditions::RideEntityInLava {
                        distance: exp_d,
                        dimension: exp_dim,
                        vehicle_type: exp_vt,
                    } => {
                        if let Some(d) = exp_d
                            && !d.matches(start.0, start.1, start.2, pos.x, pos.y, pos.z)
                        {
                            return false;
                        }
                        if let Some(dim) = exp_dim
                            && !predicate::matches_id(dim, &dimension)
                        {
                            return false;
                        }
                        if let Some(vt) = exp_vt {
                            let Some(actual) = vehicle_type.as_deref() else {
                                return false;
                            };
                            if !vt.matches(rocketmc_data::tag::RegistryKey::EntityType, actual) {
                                return false;
                            }
                        }
                        true
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::ShotCrossbow { item_id } => {
                self.trigger_criterion_event("minecraft:shot_crossbow", |cond| match cond {
                    CriterionConditions::ShotCrossbow(pred) => pred.matches(&item_id, 1, &[]),
                    _ => false,
                });
            }

            AdvancementTrigger::AvoidVibration => {
                self.trigger_criterion_event("minecraft:avoid_vibration", |_cond| true);
            }

            AdvancementTrigger::BeeNestDestroyed {
                block_id,
                num_bees_inside,
            } => {
                self.trigger_criterion_event("minecraft:bee_nest_destroyed", |cond| match cond {
                    CriterionConditions::BeeNestDestroyed {
                        block,
                        num_bees_inside: req_bees,
                    } => {
                        block
                            .as_ref()
                            .is_none_or(|b| predicate::matches_id(b, &block_id))
                            && req_bees.is_none_or(|r| num_bees_inside >= r)
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::ChanneledLightning { victim_type } => {
                self.trigger_criterion_event("minecraft:channeled_lightning", |cond| match cond {
                    CriterionConditions::ChanneledLightning { victim_type: req } => req
                        .as_ref()
                        .is_none_or(|r| predicate::matches_id(r, &victim_type)),
                    _ => false,
                });
            }

            AdvancementTrigger::LightningStrike {
                bystander_type,
                blocks_set_on_fire,
                distance,
            } => {
                self.trigger_criterion_event("minecraft:lightning_strike", |cond| match cond {
                    CriterionConditions::LightningStrike {
                        bystander_type: req_b,
                        blocks_set_on_fire: req_fire,
                        distance_max,
                    } => {
                        if let Some(r) = req_b {
                            let Some(b) = bystander_type.as_deref() else {
                                return false;
                            };
                            if !predicate::matches_id(r, b) {
                                return false;
                            }
                        }
                        if let Some(f) = req_fire
                            && blocks_set_on_fire != *f
                        {
                            return false;
                        }
                        if let Some(max_d) = distance_max
                            && distance > *max_d
                        {
                            return false;
                        }
                        true
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::KillMobNearSculkCatalyst => {
                self.trigger_criterion_event("minecraft:kill_mob_near_sculk_catalyst", |_cond| {
                    let pos = self.position().to_block_pos();
                    let world = self.world();
                    for dx in -8..=8 {
                        for dy in -8..=8 {
                            for dz in -8..=8 {
                                let check = BlockPos::new(pos.0.x + dx, pos.0.y + dy, pos.0.z + dz);
                                if world.get_block(&check) == &rocketmc_data::Block::SCULK_CATALYST
                                {
                                    return true;
                                }
                            }
                        }
                    }
                    false
                });
            }

            AdvancementTrigger::HeroOfTheVillage => {
                self.trigger_criterion_event("minecraft:hero_of_the_village", |_cond| true);
            }

            AdvancementTrigger::PlayerInteractedWithEntity {
                entity_type,
                item_id,
                is_baby,
                player_wearing_safe_armor,
                variants,
                body_item,
            } => {
                let body_item = body_item
                    .as_ref()
                    .map(|(item, damage)| (item.as_str(), *damage));
                self.trigger_criterion_event("minecraft:player_interacted_with_entity", |cond| {
                    match cond {
                        CriterionConditions::PlayerInteractedWithEntity {
                            entity,
                            item,
                            player,
                        } => {
                            if let Some(e) = entity
                                && !e.matches(&entity_type, None, Some(is_baby), None)
                            {
                                return false;
                            }
                            if let Some(e) = entity
                                && !e.matches_component_variants(&variants)
                            {
                                return false;
                            }
                            if let Some(e) = entity
                                && !e.matches_body_item(body_item)
                            {
                                return false;
                            }
                            if let Some(i) = item
                                && !i.matches(&item_id, 1, &[])
                            {
                                return false;
                            }
                            if let Some(p) = player
                                && p.safe_armor_disallowed == Some(true)
                                && player_wearing_safe_armor
                            {
                                return false;
                            }
                            true
                        }
                        _ => false,
                    }
                });
            }

            AdvancementTrigger::ThrownItemPickedUpByEntity {
                entity_type,
                item_id,
                is_baby,
                player_wearing_safe_armor,
            } => {
                self.trigger_criterion_event("minecraft:thrown_item_picked_up_by_entity", |cond| {
                    match cond {
                        CriterionConditions::ThrownItemPickedUpByEntity {
                            entity,
                            item,
                            player,
                        } => {
                            if let Some(e) = entity
                                && !e.matches(&entity_type, None, Some(is_baby), None)
                            {
                                return false;
                            }
                            if let Some(i) = item
                                && !i.matches(&item_id, 1, &[])
                            {
                                return false;
                            }
                            if let Some(p) = player
                                && p.safe_armor_disallowed == Some(true)
                                && player_wearing_safe_armor
                            {
                                return false;
                            }
                            true
                        }
                        _ => false,
                    }
                });
            }

            AdvancementTrigger::PlayerShearedEquipment {
                entity_type,
                item_id,
            } => {
                self.trigger_criterion_event(
                    "minecraft:player_sheared_equipment",
                    |cond| match cond {
                        CriterionConditions::PlayerShearedEquipment { entity, item } => {
                            entity
                                .as_ref()
                                .is_none_or(|e| e.matches(&entity_type, None, None, None))
                                && item.as_ref().is_none_or(|i| i.matches(&item_id, 1, &[]))
                        }
                        _ => false,
                    },
                );
            }

            AdvancementTrigger::StartedRiding {
                vehicle_type,
                passenger_type,
            } => {
                self.trigger_criterion_event("minecraft:started_riding", |cond| match cond {
                    CriterionConditions::StartedRiding(Some(pred)) => {
                        if let Some(vt) = &pred.vehicle_type {
                            let Some(actual_v) = vehicle_type.as_deref() else {
                                return false;
                            };
                            if !vt.matches(rocketmc_data::tag::RegistryKey::EntityType, actual_v) {
                                return false;
                            }
                        }
                        if let Some(pt) = &pred.passenger_type {
                            let Some(actual_p) = passenger_type.as_deref() else {
                                return false;
                            };
                            if !pt.matches(rocketmc_data::tag::RegistryKey::EntityType, actual_p) {
                                return false;
                            }
                        }
                        true
                    }
                    CriterionConditions::StartedRiding(None) => true,
                    _ => false,
                });
            }

            AdvancementTrigger::SummonedEntity { entity_type } => {
                self.trigger_criterion_event("minecraft:summoned_entity", |cond| match cond {
                    CriterionConditions::SummonedEntity(pred) => {
                        pred.matches(&entity_type, None, None, None)
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::CrafterRecipeCrafted { recipe_id } => {
                self.trigger_criterion_event(
                    "minecraft:crafter_recipe_crafted",
                    |cond| match cond {
                        CriterionConditions::CrafterRecipeCrafted(r) => {
                            predicate::matches_id(r, &recipe_id)
                        }
                        _ => false,
                    },
                );
            }

            AdvancementTrigger::EffectsChanged { source } => {
                // Vanilla `EffectsChangedTrigger`: every listed effect must
                // be active simultaneously, and the optional source entity
                // predicate must match the effect's source (the axolotl for
                // `husbandry/kill_axolotl_target`).
                let active: Vec<&str> = self
                    .get_active_effects()
                    .iter()
                    .map(|effect| effect.effect_type.minecraft_name)
                    .collect();
                self.trigger_criterion_event("minecraft:effects_changed", |cond| match cond {
                    CriterionConditions::EffectsChanged {
                        effects,
                        source: exp_source,
                    } => {
                        effects
                            .iter()
                            .all(|effect| active.contains(&effect.as_str()))
                            && exp_source.as_ref().is_none_or(|s| {
                                source
                                    .as_deref()
                                    .is_some_and(|src| s.matches(src, None, None, None))
                            })
                    }
                    _ => false,
                });
            }

            AdvancementTrigger::SpearMobs { count } => {
                self.trigger_criterion_event("minecraft:spear_mobs", |cond| match cond {
                    CriterionConditions::SpearMobs { count: req } => req.is_none_or(|r| count >= r),
                    _ => false,
                });
            }

            AdvancementTrigger::UsedTotem { item_id } => {
                self.trigger_criterion_event("minecraft:used_totem", |cond| match cond {
                    CriterionConditions::UsedTotem(pred) => pred.matches(&item_id, 1, &[]),
                    _ => false,
                });
            }

            AdvancementTrigger::Tick => {
                self.trigger_criterion_event("minecraft:tick", |_cond| true);
            }
        }
    }
}
