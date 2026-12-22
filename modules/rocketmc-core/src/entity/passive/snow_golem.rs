use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use rocketmc_data::damage::DamageType;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_nbt::compound::NbtCompound;

use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        ranged_attack::RangedAttackGoal, wander_around::WanderAroundGoal,
    },
    item::ItemEntity,
    mob::{Mob, MobEntity, RangedAttackMob},
    player::Player,
    projectile::snowball::SnowballEntity,
};

const SNOW_GOLEM_HUNTS: &[Hunt] = &[Hunt::new(1, TargetMatch::Enemy, true)];

pub struct SnowGolemEntity {
    pub mob_entity: MobEntity,
    pub has_pumpkin: AtomicBool,
}

impl SnowGolemEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let snow_golem = Self {
            mob_entity,
            has_pumpkin: AtomicBool::new(true),
        };
        let mob_arc = Arc::new(snow_golem);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };
        let ranged_weak: Weak<dyn RangedAttackMob> = {
            let ranged_arc: Arc<dyn RangedAttackMob> = mob_arc.clone();
            Arc::downgrade(&ranged_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;
            let target_selector = &mob_arc.mob_entity.target_selector;

            goal_selector.add_goal(
                1,
                Box::new(RangedAttackGoal::new(ranged_weak, 1.25, 20, 10.0)),
            );
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 6.0),
            );
            goal_selector.add_goal(6, Box::new(RandomLookAroundGoal::default()));

            hunting::apply(target_selector, &mob_arc.mob_entity, SNOW_GOLEM_HUNTS);
        };

        mob_arc
    }

    #[must_use]
    pub fn has_pumpkin(&self) -> bool {
        self.has_pumpkin.load(Ordering::Relaxed)
    }

    pub fn set_has_pumpkin(&self, has_pumpkin: bool) {
        self.has_pumpkin.store(has_pumpkin, Ordering::Relaxed);
        let entity = self.get_entity();
        let flags = if has_pumpkin { 16u8 } else { 0u8 };
        entity.set_synced_data(
            rocketmc_data::tracked_data::snow_golem::DATA_PUMPKIN_ID,
            flags as i8,
        );
    }

    pub fn throw_snowball(&self, target: &Arc<dyn EntityBase>) {
        let entity = self.get_entity();
        let world = entity.world.load_full();

        let snowball_entity = Entity::new(world.clone(), entity.pos.load(), &EntityType::SNOWBALL);
        let snowball = SnowballEntity::new_shot(snowball_entity, entity);

        let mob_pos = entity.pos.load();
        let target_entity = target.get_entity();
        let target_pos = target_entity.pos.load();
        let target_height = f64::from(target_entity.entity_dimension.load().height);

        let dx = target_pos.x - mob_pos.x;
        let dy = (target_pos.y + target_height / 3.0) - snowball.get_entity().pos.load().y;
        let dz = target_pos.z - mob_pos.z;
        let horizontal_distance = dx.hypot(dz);
        let yo = horizontal_distance * 0.2;

        snowball.thrown.set_velocity(dx, dy + yo, dz, 1.6, 12.0);

        if !entity.silent.load(Ordering::Relaxed) {
            // Vanilla `SnowGolem.performRangedAttack`: snow_golem.shoot, pitch 0.4 / (rand * 0.4 + 0.8).
            world.play_sound_fine(
                Sound::EntitySnowGolemShoot,
                SoundCategory::Neutral,
                &mob_pos,
                1.0,
                0.4 / (rand::random::<f32>() * 0.4 + 0.8),
            );
        }

        let snowball_arc: Arc<dyn EntityBase> = Arc::new(snowball);
        world.spawn_entity(snowball_arc);
    }
}

impl Mob for SnowGolemEntity {
    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_bool("RocketMc", self.has_pumpkin());
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(rocketmc) = nbt.get_bool("RocketMc") {
            self.set_has_pumpkin(rocketmc);
        }
    }

    fn is_sensitive_to_water(&self) -> bool {
        true
    }

    /// Vanilla `SnowGolem.aiStep`: water or rain hurts (drowning damage) and so does standing
    /// in a biome whose altitude-adjusted temperature is above 1.0 (fire damage).
    fn mob_tick(&self, caller: &dyn EntityBase) {
        let entity = self.get_entity();
        if !entity.is_alive() {
            return;
        }
        if entity.is_in_water_or_rain() {
            caller.damage(caller, 1.0, DamageType::DROWN);
        }
        let world = entity.world.load();
        let pos = entity.block_pos.load();
        let temperature = world.get_biome(&pos).weather.compute_temperature(
            f64::from(pos.0.x),
            pos.0.y,
            f64::from(pos.0.z),
            world.sea_level,
        );
        if temperature > 1.0 {
            caller.damage(caller, 1.0, DamageType::ON_FIRE);
        }
    }

    /// Vanilla `SnowGolem.aiStep`: with mob griefing on, a snow layer forms on the four blocks
    /// around its feet when they are air and can hold snow. Fires `EntityBlockFormEvent`.
    fn mob_ai_step(&self) {
        let entity = self.get_entity();
        let world = entity.world.load_full();
        if !world.level_info.load().game_rules.mob_griefing {
            return;
        }
        let pos = entity.pos.load();
        let source = world.get_entity_by_uuid(entity.entity_uuid);
        for i in 0..4i32 {
            let block_pos = rocketmc_util::math::position::BlockPos::new(
                (pos.x + f64::from(i % 2 * 2 - 1) * 0.25).floor() as i32,
                pos.y.floor() as i32,
                (pos.z + f64::from(i / 2 % 2 * 2 - 1) * 0.25).floor() as i32,
            );
            if !world.get_block_state(&block_pos).is_air()
                || !crate::block::blocks::snow::can_place_at(world.as_ref(), &block_pos)
            {
                continue;
            }
            let snow_state_id = rocketmc_data::Block::SNOW.default_state.id;
            if let Some(source) = &source
                && let Some(server) = world.server.upgrade()
            {
                let mut event =
                    crate::plugin::api::events::block::entity_block_form::EntityBlockFormEvent::new(
                        source.clone(),
                        block_pos,
                        world.clone(),
                        snow_state_id,
                    );
                server.plugin_manager.fire_blocking(&server, &mut event);
                if event.cancelled {
                    continue;
                }
            }
            world.set_block_state(
                &block_pos,
                snow_state_id,
                crate::world::BlockFlags::NOTIFY_ALL,
            );
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn remove_when_far_away(&self, _distance_sq: f64) -> bool {
        false
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let flags = if self.has_pumpkin() { 16u8 } else { 0u8 };
        entity.set_synced_data(
            rocketmc_data::tracked_data::snow_golem::DATA_PUMPKIN_ID,
            flags as i8,
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        if item_stack.get_item() == &Item::SHEARS && self.has_pumpkin() {
            let entity = self.get_entity();
            let world = entity.world.load();
            if let Some(server) = world.server.upgrade() {
                let mut event = crate::plugin::api::events::player::player_shear_entity::PlayerShearEntityEvent {
                    player: player.clone(),
                    entity_id: entity.entity_id,
                    hand: 0,
                    cancelled: false,
                };
                server.plugin_manager.fire_blocking(&server, &mut event);
                if event.cancelled {
                    return false;
                }
            }
            self.set_has_pumpkin(false);
            let pos = entity.pos.load();
            world.play_sound(Sound::EntitySnowGolemShear, SoundCategory::Players, &pos);
            let item_entity = Arc::new(ItemEntity::new(
                Entity::new(world.clone(), pos, &EntityType::ITEM),
                ItemStack::new(1, &Item::CARVED_PUMPKIN),
            ));
            world.spawn_entity(item_entity);
            if player.gamemode.load() != rocketmc_util::GameMode::Creative {
                let _ = item_stack.damage_item(1);
            }
            return true;
        }
        false
    }
}

impl RangedAttackMob for SnowGolemEntity {
    fn perform_ranged_attack(&self, target: &Arc<dyn EntityBase>, _power: f32) {
        self.throw_snowball(target);
    }
}

impl SnowGolemEntity {
    /// Removes the pumpkin and drops it, as when a dispenser shears the golem.
    pub fn shear(&self, category: SoundCategory) {
        let entity = self.get_entity();
        let world = entity.world.load();
        self.set_has_pumpkin(false);
        let pos = entity.pos.load();
        world.play_sound(Sound::EntitySnowGolemShear, category, &pos);
        let item_entity = Arc::new(ItemEntity::new(
            Entity::new(world.clone(), pos, &EntityType::ITEM),
            ItemStack::new(1, &Item::CARVED_PUMPKIN),
        ));
        world.spawn_entity(item_entity);
    }
}
