#[allow(clippy::wildcard_imports)]
use super::*;

impl JavaClient {
    #[expect(clippy::too_many_lines)]
    pub fn handle_interact(
        &self,
        player: &Arc<Player>,
        interact: &SInteract,
        server: &Arc<Server>,
    ) {
        if !player.has_client_loaded() {
            return;
        }
        player.update_last_action_time();
        let entity_id = interact.entity_id;

        let sneaking = interact.sneaking;
        let player_entity = &player.get_entity();
        if player_entity.is_sneaking() != sneaking {
            player_entity.set_sneaking(sneaking);
        }
        let Ok(action) = ActionType::try_from(interact.r#type.0) else {
            self.try_kick(&TextComponent::text("Invalid action type"));
            return;
        };

        // Resolve the target entity for the event
        let world = player_entity.world.load_full();
        let player_target = world.get_player_by_id(entity_id.0);
        let target: Option<Arc<dyn EntityBase>> = player_target
            .as_ref()
            .map(|p| Arc::clone(p) as Arc<dyn EntityBase>)
            .or_else(|| world.get_entity_by_id(entity_id.0));

        if let Some(target) = target {
            if !player.can_interact_with_entity(target.as_ref(), 1.0) {
                return;
            }
            if player.gamemode.load() == GameMode::Spectator {
                if entity_id.0 != player.entity_id() && !player.fire_start_spectating(entity_id.0) {
                    return;
                }
                player.camera_target_id.store(Some(entity_id.0));
                player.try_send_client_packet(&CSetCamera::new(entity_id));
                return;
            }
            send_cancellable_blocking! {{
                server;
                PlayerInteractEntityEvent::new(
                    player,
                    Arc::clone(&target),
                    action,
                    interact.target_position,
                    sneaking,
                );

                'after: {
                    match event.action {
                        ActionType::Attack => {
                            let config = &server.advanced_config.pvp;
                            if !config.enabled {
                                return;
                            }

                            if entity_id.0 == player.entity_id() {
                                self.try_kick(&TextComponent::translate_cross(translation::java::MULTIPLAYER_DISCONNECT_INVALID_ENTITY_ATTACKED, translation::java::MULTIPLAYER_DISCONNECT_INVALID_ENTITY_ATTACKED, []));
                                return;
                            }

                            if let Some(player_victim) = &player_target {
                                if player_victim.living_entity.health.load() <= 0.0 {
                                    return;
                                }
                                if config.protect_creative
                                    && player_victim.gamemode.load() == GameMode::Creative
                                {
                                    world
                                        .play_sound(
                                            Sound::EntityPlayerAttackNodamage,
                                            SoundCategory::Players,
                                            &player_victim.position(),
                                        )
                                        ;
                                    return;
                                }
                            }
                            player.attack(&event.target);
                        }
                        ActionType::Interact | ActionType::InteractAt => {
                            if event.action == ActionType::InteractAt
                                && let Some(pos) = interact.target_position
                            {
                                let mut at_event = crate::plugin::api::events::player::player_interact_at_entity::PlayerInteractAtEntityEvent::new(
                                    player.clone(),
                                    entity_id.0,
                                    pos.x,
                                    pos.y,
                                    pos.z,
                                    u8::from(interact.hand.map_or(0, |h| h.0) != 0),
                                );
                                server.plugin_manager.fire_blocking(server, &mut at_event);
                                if at_event.cancelled {
                                    return;
                                }
                                if let Ok(at_hand) = rocketmc_util::Hand::from_packet_id(
                                    interact.hand.map_or(0, |h| h.0),
                                ) && event
                                    .target
                                    .interact_at(
                                        player,
                                        at_hand,
                                        rocketmc_util::math::vector3::Vector3::new(
                                            pos.x,
                                            pos.y,
                                            pos.z,
                                        ),
                                    )
                                    .unwrap_or(false)
                                {
                                    return;
                                }
                            }
                            let packet_hand = interact.hand.map_or(0, |hand| hand.0);
                            let Ok(mut hand) = rocketmc_util::Hand::from_packet_id(packet_hand)
                            else {
                                return;
                            };
                            let mut stack = player.inventory().get_stack_in_hand(hand);
                            let mut before = stack.clone();
                            // Vanilla 26.3 `Player.interactOn` →
                            // `Mob.interact` → `checkAndHandleImportantInteractions`:
                            // a name tag or spawn egg in the interaction hand
                            // acts on the mob BEFORE `mobInteract`, with no
                            // sneaking (secondary-use) condition. The
                            // 1.21-era `Player.interactOn.isSecondaryUseActive`
                            // gate is gone from 26.3, so a sneaking
                            // right-click reaches the entity's own interaction
                            // too (sneaking while holding gold still barters
                            // with a piglin). Entities that must skip while
                            // sneaking (boats, minecarts, cushions) check
                            // `is_sneaking` inside their own `interact`,
                            // exactly like vanilla `Boat.interact`.
                            let important_item = stack.item.id == Item::NAME_TAG.id
                                || rocketmc_data::entity::entity_from_egg(stack.item.id).is_some();
                            let mut item_path_consumed = false;
                            if important_item {
                                server.item_registry.use_on_entity(
                                    &mut stack,
                                    player,
                                    event.target.clone(),
                                );
                                // `NameTagItem.interactLivingEntity` consumes
                                // only when the tag has a custom name (and the
                                // target accepts it); a failed attempt falls
                                // through to `mobInteract` like vanilla.
                                item_path_consumed = !stack.are_equal(&before);
                            }
                            let native_interaction = if item_path_consumed {
                                None
                            } else {
                                event.target.interact_with_hand(player, &mut stack, hand)
                            };
                            let interacted = if item_path_consumed {
                                true
                            } else if let Some(handled) = native_interaction {
                                handled
                            } else {
                                hand = rocketmc_util::Hand::Right;
                                stack = player.inventory().held_item();
                                before = stack.clone();
                                event.target.interact(player, &mut stack)
                            };
                            // Vanilla `Mob.interact` emits the
                            // `entity_interact` game event (for sculk
                            // listeners) whenever the interaction consumes an
                            // action — from either
                            // `checkAndHandleImportantInteractions` (name
                            // tags, spawn eggs) or `mobInteract`.
                            if interacted {
                                world.emit_game_event_with_context(
                                    rocketmc_data::game_event::GameEvent::EntityInteract.name(),
                                    event.target.get_entity().pos.load(),
                                    &crate::world::game_event::GameEventContext {
                                        source_entity: Some(player.as_ref()),
                                    },
                                );
                                // Vanilla `ServerGamePacketListenerImpl.handleInteract`:
                                // a consumed interaction swings the arm server-side
                                // (`swingAndResetAttackStrength` with the held item's
                                // interact animation), so other players see the swing.
                                player.swing_hand(hand, true);
                            }
                            let item_id = before.item.id;
                            if !interacted && !item_path_consumed {
                                server
                                    .item_registry
                                    .use_on_entity(&mut stack, player, event.target.clone());
                            }
                            if interacted || !stack.are_equal(&before) {
                                let is_baby =
                                    event.target.get_entity().age.load(Ordering::Relaxed) < 0;
                                let player_wearing_safe_armor =
                                    crate::entity::mob::piglin_ai::PiglinAi::is_wearing_safe_armor(
                                        &player.living_entity,
                                    );
                                // Vanilla evaluates the entity predicate after
                                // the interaction: data components (frog
                                // variants) and the body equipment (wolf
                                // armor repair).
                                let variants = crate::entity::player::advancement::trigger::entity_variant_components(
                                    event.target.as_ref(),
                                );
                                let body_item = event.target.body_equipment_snapshot();
                                player.trigger_advancement(
                                    crate::entity::player::advancement::trigger::AdvancementTrigger::PlayerInteractedWithEntity {
                                        entity_type: format!(
                                            "minecraft:{}",
                                            event.target.get_entity().entity_type.resource_name
                                        ),
                                        item_id: before.item.registry_key.to_string(),
                                        is_baby,
                                        player_wearing_safe_armor,
                                        variants,
                                        body_item,
                                    },
                                );
                            }
                            // The `ITEM_USED`/`BROKEN` statistics count the
                            // item-path consumption only: a native entity
                            // interaction that consumed the item itself (a
                            // piglin taking the gold ingot) must not count,
                            // matching the old `native_interaction.is_none()`
                            // gate — but a hand-aware handler that returned
                            // `false` followed by an item-path consumption
                            // (armour put on a piglin) now counts too.
                            let native_path_consumed = interacted && !item_path_consumed;
                            if !native_path_consumed && !stack.are_equal(&before) {
                                player.increment_stat(StatisticCategory::Used, item_id as i32, 1);
                                if before.is_damageable() && stack.is_empty() {
                                    player.increment_stat(
                                        StatisticCategory::Broken,
                                        item_id as i32,
                                        1,
                                    );
                                    player.world().send_entity_status(
                                        player.get_entity(),
                                        equipment_break_status(&EquipmentSlot::MAIN_HAND),
                                        ActorEventID::None,
                                    );
                                }
                            }
                            let changed = !stack.are_equal(&before);
                            player.inventory().set_stack_in_hand(hand, stack.clone());
                            // A mob bucket pickup (fish, axolotl, tadpole) or any
                            // other interaction that swaps the held item must
                            // reach the client at once, or the player keeps
                            // seeing the old item (a plain water bucket).
                            if changed {
                                let slot_index = match hand {
                                    rocketmc_util::Hand::Right => {
                                        player.inventory().get_selected_slot() as usize
                                    }
                                    rocketmc_util::Hand::Left => {
                                        rocketmc_inventory::player::player_inventory::PlayerInventory::OFF_HAND_SLOT
                                    }
                                };
                                player.sync_hand_slot(slot_index, stack);
                            }
                        }
                    }
                }
            }}
        } else {
            // Entity not found
            send_cancellable_blocking! {{
                server;
                PlayerInteractUnknownEntityEvent::new(player, entity_id.0, action);

                'after: {
                    // Vanilla ignores interactions with entities that are
                    // already gone (e.g. a minecart/armor stand broken by the
                    // previous hit); it never disconnects for this.
                    if event.action == ActionType::Attack {
                        debug!(
                            "Player id {} attacked entity id {}, which no longer exists; ignoring.",
                            player.entity_id(),
                            event.entity_id
                        );
                    }
                }
            }}
        }
    }
}
