use crate::enchantment::EnchantmentHelper;
use crate::entity::EntityBase;
use crate::entity::player::Player;
use rand::RngExt;
use rocketmc_data::Block;
use rocketmc_data::attributes::Attributes;
use rocketmc_data::damage::DamageType;
use rocketmc_data::effect::StatusEffect;
use rocketmc_data::enchantment::Enchantment;
use rocketmc_data::entity::EntityStatus;
use rocketmc_protocol::bedrock::server::actor_event::ActorEventID;
use rocketmc_protocol::codec::var_int::VarInt;
use rocketmc_util::GameMode;
use std::sync::atomic::{AtomicI32, Ordering};

pub const MAX_AIR: i32 = 300;
pub const AIR_RECOVERY_RATE: i32 = 4;
pub const AIR_DEPLETION_RATE: i32 = 1;
pub const DROWNING_INTERVAL: i32 = 20;
pub const DROWNING_DAMAGE: f32 = 2.0;

pub struct BreathManager {
    pub air_supply: AtomicI32,
    pub drowning_tick: AtomicI32,
}

impl Default for BreathManager {
    fn default() -> Self {
        Self {
            air_supply: AtomicI32::new(MAX_AIR),
            drowning_tick: AtomicI32::new(0),
        }
    }
}

impl BreathManager {
    pub fn tick(&self, player: &Player) {
        let mode = player.gamemode.load();

        // Vanilla `LivingEntity.aiStep`: `canDrownInWater` is false while the
        // player's invulnerable ability is set (creative/spectator), so air
        // only ever recovers.
        if matches!(mode, GameMode::Creative | GameMode::Spectator) {
            if self.air_supply.load(Ordering::Relaxed) != MAX_AIR {
                self.air_supply.store(MAX_AIR, Ordering::Relaxed);
                self.send_air_supply(player);
            }
            self.drowning_tick.store(0, Ordering::Relaxed);
            return;
        }

        let entity = player.get_entity();
        let living = &player.living_entity;
        let world = player.world();

        // Vanilla `MobEffectUtil.hasWaterBreathing` also honors conduit
        // power, and `BREATH_OF_THE_NAUTILUS` suppresses drowning as well.
        let water_breathing = living.has_effect(&StatusEffect::WATER_BREATHING)
            || living.has_effect(&StatusEffect::CONDUIT_POWER);
        let nautilus_breathing = living.has_effect(&StatusEffect::BREATH_OF_THE_NAUTILUS);

        // Vanilla checks `isEyeInFluid(WATER)` and skips the whole drowning
        // branch while the eye is inside a bubble column.
        let in_water = entity.is_submerged_in_water()
            && world.get_block(&entity.get_eye_pos().to_block_pos()) != &Block::BUBBLE_COLUMN;

        if in_water && !water_breathing && !nautilus_breathing {
            // Vanilla `decreaseAirSupply`: the oxygen-bonus attribute (granted
            // by the Respiration enchantment) gives a `1/(bonus+1)` chance per
            // tick to keep the current air supply. The attribute is fed by
            // the enchantment, so the enchantment level is used as a fallback
            // for equipment that only carries the enchantment.
            let oxygen_bonus =
                living
                    .get_attribute_value(&Attributes::OXYGEN_BONUS)
                    .max(f64::from(EnchantmentHelper::get_enchantment_level(
                        &Enchantment::RESPIRATION,
                        player,
                    )));
            let decrements =
                oxygen_bonus <= 0.0 || rand::rng().random::<f64>() < 1.0 / (oxygen_bonus + 1.0);

            let prev = self.air_supply.load(Ordering::Relaxed);
            let mut new_air = if decrements {
                prev.wrapping_sub(AIR_DEPLETION_RATE)
            } else {
                prev
            };
            if new_air != prev {
                if let Some(server) = world.server.upgrade() {
                    let mut event =
                        crate::plugin::api::events::entity::entity_air_change::EntityAirChangeEvent::new(
                            player.entity_id(),
                            new_air,
                        );
                    server.plugin_manager.fire_blocking(&server, &mut event);
                    if event.cancelled {
                        return;
                    }
                    new_air = event.amount.clamp(-DROWNING_INTERVAL, MAX_AIR);
                }
                self.air_supply.store(new_air, Ordering::Relaxed);
                self.send_air_supply(player);
            }

            // Vanilla `shouldTakeDrowningDamage`: air supply counts down
            // through the negatives; at -20 the player takes 2 drowning
            // damage, the supply resets to 0 and the drown-particle entity
            // event (67) is broadcast. Routed through `Player::damage` so the
            // `drowningDamage` game rule and the invulnerability checks apply.
            if new_air <= -DROWNING_INTERVAL {
                self.air_supply.store(0, Ordering::Relaxed);
                self.send_air_supply(player);
                world.send_entity_status(entity, EntityStatus::DrownParticles, ActorEventID::None);
                player.damage(player, DROWNING_DAMAGE, DamageType::DROWN);
            }
        } else if (in_water && (!nautilus_breathing || water_breathing)) || !in_water {
            // Air only recovers outside water, or inside water while the
            // effects allow it (vanilla `shouldEffectsRefillAirsupply`).
            let prev = self.air_supply.load(Ordering::Relaxed);
            if prev < MAX_AIR {
                let mut new_air = (prev + AIR_RECOVERY_RATE).min(MAX_AIR);
                if let Some(server) = world.server.upgrade() {
                    let mut event =
                        crate::plugin::api::events::entity::entity_air_change::EntityAirChangeEvent::new(
                            player.entity_id(),
                            new_air,
                        );
                    server.plugin_manager.fire_blocking(&server, &mut event);
                    if event.cancelled {
                        return;
                    }
                    new_air = event.amount.clamp(-DROWNING_INTERVAL, MAX_AIR);
                }
                self.air_supply.store(new_air, Ordering::Relaxed);
                self.send_air_supply(player);
            }
            self.drowning_tick.store(0, Ordering::Relaxed);
        }
    }

    pub fn send_air_supply(&self, player: &Player) {
        // Vanilla syncs the raw (possibly negative) air supply; the client
        // renders no bubbles for values <= 0.
        let air = self
            .air_supply
            .load(Ordering::Relaxed)
            .clamp(-DROWNING_INTERVAL, MAX_AIR);

        let mut bedrock_meta =
            rocketmc_protocol::bedrock::client::set_actor_data::SyncedActorDataList::new();
        bedrock_meta.set(
            rocketmc_protocol::bedrock::client::set_actor_data::entity_data_key::AIR_SUPPLY,
            rocketmc_protocol::bedrock::client::set_actor_data::MetadataValue::Short(air as i16),
        );

        player.get_entity().set_synced_data(
            rocketmc_data::tracked_data::entity::DATA_AIR_SUPPLY_ID,
            VarInt(air),
        );
        player.get_entity().send_bedrock_actor_data(&bedrock_meta);
    }

    pub fn reset(&self, player: &Player) {
        self.air_supply.store(MAX_AIR, Ordering::Relaxed);
        self.send_air_supply(player);
        self.drowning_tick.store(0, Ordering::Relaxed);
    }
}
