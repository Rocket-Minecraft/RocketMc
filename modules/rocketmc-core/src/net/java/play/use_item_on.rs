#[allow(clippy::wildcard_imports)]
use super::*;
use crate::item::registry::should_try_block_placement;
use rocketmc_data::block_properties::BlockProperties;
use rocketmc_data::dimension::Dimension;

impl JavaClient {
    #[allow(clippy::too_many_lines)]
    pub fn handle_use_item_on(
        &self,
        player: &Arc<Player>,
        use_item_on: &SUseItemOn,
        server: &Arc<Server>,
    ) -> Result<(), BlockPlacingError> {
        if !player.has_client_loaded() {
            return Ok(());
        }
        player.update_last_action_time();
        self.update_sequence(use_item_on.sequence.0);

        let position = use_item_on.position;
        let cursor_pos = use_item_on.cursor_pos;

        let mut should_try_decrement = false;

        if !player.can_interact_with_block_at(&position, 1.0) {
            // TODO: maybe log?
            return Err(BlockPlacingError::BlockOutOfReach);
        }

        let Ok(face) = BlockDirection::try_from(use_item_on.face.0) else {
            return Err(BlockPlacingError::InvalidBlockFace);
        };

        let Ok(hand) = Hand::from_packet_id(use_item_on.hand.0) else {
            return Err(BlockPlacingError::InvalidHand);
        };

        if player.gamemode.load() == GameMode::Spectator {
            let entity = player.get_entity();
            let world = entity.world.load_full();
            let block = world.get_block(&position);

            let event = PlayerInteractEvent::new(
                player,
                InteractAction::RightClickBlock,
                block,
                Some(position),
            );

            send_cancellable_blocking! {{
                server;
                event;
                'cancelled: {
                    let state_id = world.get_block_state_id(&position);
                    player.try_send_client_packet(&CBlockUpdate::new(
                        position,
                        VarInt(i32::from(state_id.as_u16())),
                    ));
                    return Ok(());
                }
            }}

            // Vanilla 26.3: spectators interact with portals to teleport. A use
            // key press on a nether portal, end portal or end gateway teleports
            // the spectator without creating a return portal (MC-46421).
            let portal_target_world = |block: &rocketmc_data::Block| -> Option<Arc<World>> {
                let target = if block == &rocketmc_data::Block::NETHER_PORTAL {
                    if world.dimension.minecraft_name == Dimension::THE_NETHER.minecraft_name {
                        Dimension::OVERWORLD
                    } else {
                        Dimension::THE_NETHER
                    }
                } else if world.dimension.minecraft_name == Dimension::THE_END.minecraft_name {
                    Dimension::OVERWORLD
                } else {
                    Dimension::THE_END
                };
                let target_world = server.get_world_from_dimension(&target);
                (!Arc::ptr_eq(&target_world, &world)).then_some(target_world)
            };
            if block == &rocketmc_data::Block::NETHER_PORTAL
                || block == &rocketmc_data::Block::END_PORTAL
            {
                if let Some(target_world) = portal_target_world(block) {
                    entity.use_portal_manually(target_world, position);
                }
            } else if block == &rocketmc_data::Block::END_GATEWAY {
                crate::block::blocks::end_gateway::EndGatewayBlock::try_teleport_entity(
                    &world, &position, entity,
                );
            }

            if let Some(factory) = server
                .block_registry
                .get_screen_handler_factory(block, player, &position, server, &world)
            {
                player.open_handled_screen(factory.as_ref(), Some(position));
            }
            return Ok(());
        }

        let inventory = player.inventory();
        let held_item = inventory.held_item();
        let off_hand_item = inventory.off_hand_item();
        let held_item_empty = held_item.is_empty();
        let off_hand_item_empty = off_hand_item.is_empty();

        let mut item = inventory.get_stack_in_hand(hand);
        let before = item.clone();
        let item_id = item.item.id;
        player.increment_stat(StatisticCategory::Used, item_id as i32, 1);

        let entity = player.get_entity();
        let world = entity.world.load_full();
        let block = world.get_block(&position);

        let event = PlayerInteractEvent::new(
            player,
            InteractAction::RightClickBlock,
            block,
            Some(position),
        );

        send_cancellable_blocking! {{
            server;
            event;
            'cancelled: {
                let state_id = world.get_block_state_id(&position);
                player.try_send_client_packet(&CBlockUpdate::new(
                    position,
                    VarInt(i32::from(state_id.as_u16())),
                ));
                return Ok(());
            }
        }}

        let equipment_slot = if matches!(hand, Hand::Right) {
            EquipmentSlot::MAIN_HAND
        } else {
            EquipmentSlot::OFF_HAND
        };

        let sneaking = player.get_entity().is_sneaking();

        // Code based on the java class ServerPlayerInteractionManager
        if !(sneaking && (!held_item_empty || !off_hand_item_empty)) {
            let result = Self::call_use_item_on(
                player,
                &position,
                &cursor_pos,
                face,
                &mut item,
                &equipment_slot,
                &world,
                block,
                server,
            );
            if result.consumes_action() {
                // Vanilla `ItemUsedOnLocationTrigger.trigger` evaluates the location
                // against the block state after the interaction.
                let (block_id, state, is_smokey, biome) =
                    Self::block_use_location(&world, &position);

                player.trigger_advancement(
                    crate::entity::player::advancement::trigger::AdvancementTrigger::ItemUsedOnBlock {
                        block_id,
                        item_id: before.item.registry_key.to_string(),
                        state,
                        smokey: Some(is_smokey),
                        biome: Some(biome),
                    },
                );

                if matches!(result, BlockActionResult::SuccessServer) {
                    player.swing_hand(hand, true);
                }
                return Ok(());
            }
        }

        let slot_index = if matches!(hand, Hand::Right) {
            inventory.get_selected_slot() as usize
        } else {
            PlayerInventory::OFF_HAND_SLOT
        };

        if item.is_empty() {
            // If the hand is empty we stop here
            return Ok(());
        }

        // Vanilla `ServerPlayerGameMode.useItemOn`: items on cooldown are not
        // used on blocks.
        if player.has_item_cooldown(item.item.registry_key) {
            return Ok(());
        }

        let item_result = server
            .item_registry
            .use_on_block(&mut item, player, position, face, cursor_pos, block, server);

        if should_try_block_placement(&item_result) {
            // Check if the item is a block, because not every item can be placed :D
            let item_id = item.item.id;
            if let Some(block) = Block::from_item_id(item_id) {
                should_try_decrement =
                    Self::run_is_block_place(player, block, server, use_item_on, position, face)?;
            }
        }

        if should_try_decrement {
            // TODO: Config
            // Decrease block count
            if player.gamemode.load() != GameMode::Creative {
                item.decrement(1);
            }
        }

        let after = item.clone();

        if item_result.consumes_action() || !item.are_equal(&before) {
            let (block_id, state, is_smokey, biome) = Self::block_use_location(&world, &position);

            player.trigger_advancement(
                crate::entity::player::advancement::trigger::AdvancementTrigger::ItemUsedOnBlock {
                    block_id,
                    item_id: before.item.registry_key.to_string(),
                    state,
                    smokey: Some(is_smokey),
                    biome: Some(biome),
                },
            );
        }

        if matches!(item_result, BlockActionResult::SuccessServer) {
            player.swing_hand(hand, true);
        }

        // Broadcast the break entity status before the slot sync; the client
        // needs the old item texture in the slot for break particles.
        if !before.is_empty() && after.is_empty() {
            let slot = if slot_index == player.inventory.get_selected_slot() as usize {
                &EquipmentSlot::MAIN_HAND
            } else {
                &EquipmentSlot::OFF_HAND
            };
            if before.is_damageable() {
                player.increment_stat(StatisticCategory::Broken, before.item.id as i32, 1);
            }
            player.world().send_entity_status(
                player.get_entity(),
                equipment_break_status(slot),
                ActorEventID::None,
            );
        }

        if !after.are_equal(&before) {
            player.sync_hand_slot(slot_index, after.clone());
            inventory.set_stack_in_hand(hand, after);
        }

        Ok(())
    }

    /// Location context built when triggering `item_used_on_block` and
    /// `default_block_use` (vanilla `ItemUsedOnLocationTrigger.trigger` and
    /// `DefaultBlockInteractionTrigger.trigger`): the block after the
    /// interaction, plus the state, smokey and biome values the location
    /// predicates test.
    fn block_use_location(
        world: &World,
        position: &BlockPos,
    ) -> (String, Option<(String, String)>, bool, String) {
        let block = world.get_block(position);
        let state =
            rocketmc_data::block_properties::CopperBulbLikeProperties::handles_block_id(block.id)
                .then(|| {
                    let props =
                        rocketmc_data::block_properties::CopperBulbLikeProperties::from_state_id(
                            world.get_block_state(position).id,
                        );
                    ("lit".to_string(), props.r#lit.to_string())
                });

        let is_smokey =
            crate::block::blocks::campfire::CampfireBlock::is_smokey_pos(world, position);

        let biome = world.get_biome(position).registry_id.to_string();

        (format!("minecraft:{}", block.name), state, is_smokey, biome)
    }

    #[expect(clippy::too_many_arguments)]
    fn call_use_item_on(
        player: &Arc<Player>,
        position: &BlockPos,
        cursor_pos: &Vector3<f32>,
        face: BlockDirection,
        held_item: &mut ItemStack,
        equipment_slot: &EquipmentSlot,
        world: &Arc<World>,
        block: &Block,
        server: &Arc<Server>,
    ) -> BlockActionResult {
        let result = server.block_registry.use_with_item(
            block,
            player,
            position,
            &BlockHitResult {
                face: &face,
                cursor_pos,
            },
            held_item,
            equipment_slot,
            server,
            world,
        );

        if result.consumes_action() {
            return result;
        }

        // Vanilla only retries with `useWithoutItem` for the main hand
        // (`ServerPlayerGameMode.useItemOn`).
        if matches!(result, BlockActionResult::PassToDefaultBlockAction)
            && *equipment_slot == EquipmentSlot::MAIN_HAND
        {
            let result = server.block_registry.on_use(
                block,
                player,
                position,
                &BlockHitResult {
                    face: &face,
                    cursor_pos,
                },
                server,
                world,
            );

            if result.consumes_action() {
                // Vanilla fires `DEFAULT_BLOCK_USE` here.
                let (block_id, state, is_smokey, biome) = Self::block_use_location(world, position);

                player.trigger_advancement(
                    crate::entity::player::advancement::trigger::AdvancementTrigger::DefaultBlockUse {
                        block_id,
                        state,
                        smokey: Some(is_smokey),
                        biome: Some(biome),
                    },
                );
                return result;
            }
        }

        BlockActionResult::Pass
    }

    fn run_is_block_place(
        player: &Arc<Player>,
        block: &'static Block,
        server: &Arc<Server>,
        use_item_on: &SUseItemOn,
        location: BlockPos,
        face: BlockDirection,
    ) -> Result<bool, BlockPlacingError> {
        match server
            .block_registry
            .place_block(player, block, server, use_item_on, location, face)
        {
            Ok(Some((final_block_pos, new_state))) => {
                player.try_send_client_packet(&CBlockUpdate::new(
                    final_block_pos,
                    VarInt(i32::from(new_state.as_u16())),
                ));
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(crate::block::registry::BlockPlacingError::InvalidGamemode) => {
                Err(BlockPlacingError::InvalidGamemode)
            }
            Err(crate::block::registry::BlockPlacingError::BlockOutOfWorld) => {
                Err(BlockPlacingError::BlockOutOfWorld)
            }
        }
    }
}
