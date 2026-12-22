use std::sync::{
    Arc, Weak,
    atomic::{AtomicI32, AtomicU8, Ordering},
};

use rand::RngExt;
use rocketmc_data::BlockState;
use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::entity::{EntityStatus, EntityType};
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::Sound;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::bedrock::server::actor_event::ActorEventID;
use rocketmc_protocol::codec::item_stack_seralizer::ItemStackSerializer;
use rocketmc_protocol::codec::var_int::VarInt;
use rocketmc_util::math::{position::BlockPos, vector3::Vector3};

use crate::entity::{
    Entity, EntityBase,
    ageable::{AgeableData, AgeableMob},
    ai::goal::{
        breed::BreedGoal, escape_danger::EscapeDangerGoal, follow_parent::FollowParentGoal,
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal, swim::SwimGoal,
        tempt::TemptGoal, wander_around::WanderAroundGoal,
    },
    custom_sound::CustomSound,
    mob::{Mob, MobEntity},
    passive::animal::Animal,
    player::Player,
};

const TEMPT_ITEMS: &[&Item] = &[&Item::BAMBOO];
const SNEEZE_DURATION: i32 = 20;
const SNEEZE_WEAK_BABY_CHANCE: u32 = 500;
const SNEEZE_BABY_CHANCE: u32 = 6_000;
const SLIMEBALL_DROP_CHANCE: u32 = 700;
const EAT_DURATION: i32 = 100;
const EAT_SOUND_INTERVAL: i32 = 5;

const fn should_clear_eating_state(has_food: bool, eat_counter: i32) -> bool {
    !has_food && eat_counter > 0
}

fn is_ground_eating_item(item: &Item) -> bool {
    item.has_tag(&tag::Item::MINECRAFT_PANDA_EATS_FROM_GROUND)
}

const fn sneeze_chance_denominator(is_baby: bool, weak_gene: bool) -> Option<u32> {
    if !is_baby {
        None
    } else if weak_gene {
        Some(SNEEZE_WEAK_BABY_CHANCE)
    } else {
        Some(SNEEZE_BABY_CHANCE)
    }
}

const fn next_sneeze_counter(counter: i32) -> (i32, bool) {
    let next = counter + 1;
    if next > SNEEZE_DURATION {
        (0, true)
    } else {
        (next, false)
    }
}

pub const FLAG_SNEEZE: u8 = 2;
pub const FLAG_ROLL: u8 = 4;
pub const FLAG_SIT: u8 = 8;
pub const FLAG_ON_BACK: u8 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum PandaGene {
    #[default]
    Normal = 0,
    Lazy = 1,
    Worried = 2,
    Playful = 3,
    Brown = 4,
    Weak = 5,
    Aggressive = 6,
}

impl PandaGene {
    #[must_use]
    pub const fn from_id(id: u8) -> Self {
        match id {
            1 => Self::Lazy,
            2 => Self::Worried,
            3 => Self::Playful,
            4 => Self::Brown,
            5 => Self::Weak,
            6 => Self::Aggressive,
            _ => Self::Normal,
        }
    }

    #[must_use]
    pub const fn id(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Lazy => "lazy",
            Self::Worried => "worried",
            Self::Playful => "playful",
            Self::Brown => "brown",
            Self::Weak => "weak",
            Self::Aggressive => "aggressive",
        }
    }

    #[must_use]
    pub fn from_name(name: &str) -> Self {
        match name {
            "lazy" => Self::Lazy,
            "worried" => Self::Worried,
            "playful" => Self::Playful,
            "brown" => Self::Brown,
            "weak" => Self::Weak,
            "aggressive" => Self::Aggressive,
            _ => Self::Normal,
        }
    }

    #[must_use]
    pub fn random_gene() -> Self {
        let mut rng = rand::rng();
        if rng.random_range(0..16) == 0 {
            Self::from_id(rng.random_range(4..=6))
        } else if rng.random_range(0..8) == 0 {
            Self::from_id(rng.random_range(1..=3))
        } else {
            Self::Normal
        }
    }
}

pub struct PandaEntity {
    pub mob_entity: MobEntity,
    pub ageable_data: AgeableData,
    pub main_gene: AtomicU8,
    pub hidden_gene: AtomicU8,
    pub flags: AtomicU8,
    pub eat_counter: AtomicI32,
    pub sneeze_counter: AtomicI32,
    pub unhappy_counter: AtomicI32,
}

impl PandaEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        mob_entity.set_can_pick_up_loot(true);
        let gene = PandaGene::random_gene();
        let hidden = PandaGene::random_gene();
        let panda = Self {
            mob_entity,
            ageable_data: AgeableData::default(),
            main_gene: AtomicU8::new(gene.id()),
            hidden_gene: AtomicU8::new(hidden.id()),
            flags: AtomicU8::new(0),
            eat_counter: AtomicI32::new(0),
            sneeze_counter: AtomicI32::new(0),
            unhappy_counter: AtomicI32::new(0),
        };
        let mob_arc = Arc::new(panda);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(1, EscapeDangerGoal::new(2.0));
            goal_selector.add_goal(2, BreedGoal::new(1.0));
            goal_selector.add_goal(3, Box::new(TemptGoal::new(1.2, TEMPT_ITEMS, false)));
            goal_selector.add_goal(4, Box::new(FollowParentGoal::new(1.25)));
            goal_selector.add_goal(6, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                7,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 6.0),
            );
            goal_selector.add_goal(8, Box::new(RandomLookAroundGoal::default()));
        };

        mob_arc
    }

    #[must_use]
    pub fn get_main_gene(&self) -> PandaGene {
        PandaGene::from_id(self.main_gene.load(Ordering::Relaxed))
    }

    pub fn set_main_gene(&self, gene: PandaGene) {
        self.main_gene.store(gene.id(), Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::MAIN_GENE_ID,
            gene.id() as i8,
        );
    }

    #[must_use]
    pub fn get_hidden_gene(&self) -> PandaGene {
        PandaGene::from_id(self.hidden_gene.load(Ordering::Relaxed))
    }

    pub fn set_hidden_gene(&self, gene: PandaGene) {
        self.hidden_gene.store(gene.id(), Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::HIDDEN_GENE_ID,
            gene.id() as i8,
        );
    }

    #[must_use]
    pub fn has_flag(&self, flag: u8) -> bool {
        (self.flags.load(Ordering::Relaxed) & flag) != 0
    }

    pub fn set_flag(&self, flag: u8, val: bool) {
        let current = self.flags.load(Ordering::Relaxed);
        let new_flags = if val { current | flag } else { current & !flag };
        self.flags.store(new_flags, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::DATA_ID_FLAGS,
            new_flags as i8,
        );
    }

    #[must_use]
    pub fn is_sneezing(&self) -> bool {
        self.has_flag(FLAG_SNEEZE)
    }

    pub fn set_sneezing(&self, val: bool) {
        self.set_flag(FLAG_SNEEZE, val);
    }

    #[must_use]
    pub fn is_sitting(&self) -> bool {
        self.has_flag(FLAG_SIT)
    }

    pub fn set_sitting(&self, val: bool) {
        self.set_flag(FLAG_SIT, val);
    }

    #[must_use]
    pub fn is_on_back(&self) -> bool {
        self.has_flag(FLAG_ON_BACK)
    }

    pub fn set_on_back(&self, val: bool) {
        self.set_flag(FLAG_ON_BACK, val);
    }

    #[must_use]
    pub fn is_rolling(&self) -> bool {
        self.has_flag(FLAG_ROLL)
    }

    pub fn set_rolling(&self, val: bool) {
        self.set_flag(FLAG_ROLL, val);
    }

    fn sync_sneeze_counter(&self, value: i32) {
        self.sneeze_counter.store(value, Ordering::Relaxed);
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::panda::SNEEZE_COUNTER,
            VarInt(value),
        );
    }

    fn sync_eat_counter(&self, value: i32) {
        self.eat_counter.store(value, Ordering::Relaxed);
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::panda::EAT_COUNTER,
            VarInt(value),
        );
    }

    fn start_sneeze(&self) {
        self.set_sneezing(true);
        self.sync_sneeze_counter(0);
    }

    fn finish_sneeze(&self) {
        let entity = self.get_entity();
        let world = entity.world.load();
        self.set_sneezing(false);
        self.sync_sneeze_counter(0);
        self.play_entity_sound(Sound::EntityPandaSneeze, 1.0, 1.0);
        if !entity.is_silent() {
            world.play_bedrock_level_sound("mob.panda.sneeze", &entity.pos.load(), 0);
        }
        world.spawn_particle(
            entity.pos.load() + Vector3::new(0.0, f64::from(entity.height()) * 0.7, 0.0),
            Vector3::new(0.1, 0.1, 0.1),
            0.02,
            8,
            Particle::Sneeze,
        );
        if self.get_random().random_range(0..SLIMEBALL_DROP_CHANCE) == 0 {
            let mut drop_event =
                crate::plugin::api::events::entity::entity_drop_item::EntityDropItemEvent::new(
                    entity.entity_id,
                    "minecraft:slime_ball".to_string(),
                    1,
                );
            if let Some(server) = world.server.upgrade() {
                server
                    .plugin_manager
                    .fire_blocking(&server, &mut drop_event);
            }
            if !drop_event.cancelled {
                entity.spawn_at_location(ItemStack::new(1, &Item::SLIME_BALL));
            }
        }
        for nearby in world.get_nearby_entities(entity.pos.load(), 10.0).values() {
            let adult = nearby.get_entity();
            if adult.entity_type != &EntityType::PANDA || adult.age.load(Ordering::Relaxed) < 0 {
                continue;
            }
            let velocity = adult.velocity.load();
            adult.set_velocity(Vector3::new(velocity.x, 0.5, velocity.z));
            world.send_entity_status(adult, EntityStatus::Jump, ActorEventID::Jump);
        }
    }

    fn tick_sneeze(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if !self.is_sneezing() {
            let denominator = sneeze_chance_denominator(
                is_baby,
                self.get_main_gene() == PandaGene::Weak
                    || self.get_hidden_gene() == PandaGene::Weak,
            );
            if denominator.is_some_and(|chance| self.get_random().random_range(0..chance) == 0) {
                self.start_sneeze();
            } else {
                return;
            }
        }
        let (counter, finished) = next_sneeze_counter(self.sneeze_counter.load(Ordering::Relaxed));
        self.sync_sneeze_counter(counter);
        if counter == 1 {
            self.play_entity_sound(Sound::EntityPandaPreSneeze, 1.0, 1.0);
            if !entity.is_silent() {
                entity.world.load().play_bedrock_level_sound(
                    "mob.panda.presneeze",
                    &entity.pos.load(),
                    0,
                );
            }
        }
        if finished {
            self.finish_sneeze();
        }
    }

    fn tick_eating(&self) {
        let _entity = self.get_entity();
        let living = &self.mob_entity.living_entity;
        let held = living
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&EquipmentSlot::MAIN_HAND);
        if held.is_empty() || !is_ground_eating_item(held.item) {
            if should_clear_eating_state(false, self.eat_counter.load(Ordering::Relaxed)) {
                self.set_sitting(false);
            }
            self.sync_eat_counter(0);
            return;
        }
        if !self.is_sitting() {
            if self.get_random().random_range(0..80) != 0 {
                return;
            }
            self.set_sitting(true);
        }
        let count = self.eat_counter.load(Ordering::Relaxed) + 1;
        self.sync_eat_counter(count);
        if count % EAT_SOUND_INTERVAL == 0 {
            self.play_entity_sound(Sound::EntityPandaEat, 1.0, 1.0);
            let entity = self.get_entity();
            if !entity.is_silent() {
                entity.world.load().play_bedrock_level_sound(
                    "mob.panda.eat",
                    &entity.pos.load(),
                    0,
                );
            }
            let mut particle_data = Vec::new();
            if ItemStackSerializer::from(held.copy_with_count(1))
                .write(&mut particle_data)
                .is_ok()
            {
                let pos =
                    entity.pos.load() + Vector3::new(0.0, f64::from(entity.height()) * 0.65, 0.0);
                for player in entity.world.load().get_nearby_players(pos, 16.0) {
                    player.spawn_particle_with_data(
                        pos,
                        Vector3::new(0.15, 0.1, 0.15),
                        0.02,
                        2,
                        Particle::Item,
                        &particle_data,
                    );
                }
            }
        }
        if count > EAT_DURATION && entity_is_on_ground(self) {
            let mut remaining = held;
            remaining.decrement(1);
            self.mob_entity
                .set_item_slot(&EquipmentSlot::MAIN_HAND, remaining);
            self.set_sitting(false);
            self.sync_eat_counter(0);
        }
    }
}

fn entity_is_on_ground(panda: &PandaEntity) -> bool {
    panda.get_entity().on_ground.load(Ordering::Relaxed)
}

impl AgeableMob for PandaEntity {
    fn get_ageable_data(&self) -> &AgeableData {
        &self.ageable_data
    }

    fn default_baby_spawn_chance(&self) -> f32 {
        crate::entity::ageable::PANDA_BABY_SPAWN_CHANCE
    }
}

impl Animal for PandaEntity {
    fn is_food(&self, item_stack: &ItemStack) -> bool {
        item_stack.item.has_tag(&tag::Item::MINECRAFT_PANDA_FOOD)
    }
}

impl CustomSound for PandaEntity {
    fn death_sound(&self) -> Option<Sound> {
        Some(Sound::EntityPandaDeath)
    }

    fn hurt_sound(&self) -> Option<Sound> {
        Some(Sound::EntityPandaHurt)
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some("mob.panda.death")
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some("mob.panda.hurt")
    }
}

impl Mob for PandaEntity {
    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        self.tick_sneeze();
        self.tick_eating();
    }

    /// Vanilla `Panda.doHurtTarget`: the bite sound plays on every attack attempt.
    fn do_hurt_target(&self, target: &dyn EntityBase) -> bool {
        self.play_entity_sound(Sound::EntityPandaBite, 1.0, 1.0);
        self.get_mob_entity().try_attack(self.get_entity(), target)
    }

    fn can_dispenser_equip_into_slot(&self, slot: &EquipmentSlot) -> bool {
        *slot == rocketmc_data::data_component_impl::EquipmentSlot::MAIN_HAND
            && self.mob_entity.can_pick_up_loot()
    }

    fn wants_to_pick_up(&self, stack: &ItemStack) -> bool {
        is_ground_eating_item(stack.item)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityPandaStep, 0.15, 1.0);
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity
                .world
                .load()
                .play_bedrock_level_sound("mob.panda.step", &entity.pos.load(), 0);
        }
    }

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_string("MainGene", self.get_main_gene().as_str().to_string());
        nbt.put_string("HiddenGene", self.get_hidden_gene().as_str().to_string());
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(main) = nbt.get_string("MainGene") {
            self.set_main_gene(PandaGene::from_name(main));
        }
        if let Some(hidden) = nbt.get_string("HiddenGene") {
            self.set_hidden_gene(PandaGene::from_name(hidden));
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if is_baby {
            entity.set_synced_data(rocketmc_data::tracked_data::panda::DATA_BABY_ID, true);
        }
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::MAIN_GENE_ID,
            self.main_gene.load(Ordering::Relaxed) as i8,
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::HIDDEN_GENE_ID,
            self.hidden_gene.load(Ordering::Relaxed) as i8,
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::DATA_ID_FLAGS,
            self.flags.load(Ordering::Relaxed) as i8,
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::UNHAPPY_COUNTER,
            VarInt(self.unhappy_counter.load(Ordering::Relaxed)),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::SNEEZE_COUNTER,
            VarInt(self.sneeze_counter.load(Ordering::Relaxed)),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::panda::EAT_COUNTER,
            VarInt(self.eat_counter.load(Ordering::Relaxed)),
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        self.animal_interact(player, item_stack)
    }
}

#[cfg(test)]
mod tests {
    use rocketmc_data::item::Item;

    use super::{
        EAT_DURATION, SNEEZE_DURATION, is_ground_eating_item, next_sneeze_counter,
        should_clear_eating_state, sneeze_chance_denominator,
    };

    #[test]
    fn only_baby_pandas_sneeze_and_weak_babies_sneeze_more_often() {
        assert_eq!(sneeze_chance_denominator(false, true), None);
        assert_eq!(sneeze_chance_denominator(true, false), Some(6_000));
        assert_eq!(sneeze_chance_denominator(true, true), Some(500));
    }

    #[test]
    fn sneeze_counter_finishes_after_twenty_one_ticks() {
        let mut counter = 0;
        for _ in 0..SNEEZE_DURATION {
            let (next, finished) = next_sneeze_counter(counter);
            assert!(!finished);
            counter = next;
        }
        let (next, finished) = next_sneeze_counter(counter);
        assert_eq!(next, 0);
        assert!(finished);
    }

    #[test]
    fn panda_eating_duration_is_one_hundred_ticks() {
        assert_eq!(EAT_DURATION, 100);
    }

    #[test]
    fn panda_ground_pickup_accepts_bamboo_and_cake_from_data_tag() {
        assert!(is_ground_eating_item(&Item::BAMBOO));
        assert!(is_ground_eating_item(&Item::CAKE));
    }

    #[test]
    fn panda_clears_temporary_sit_when_food_disappears_mid_eating() {
        assert!(should_clear_eating_state(false, 1));
        assert!(should_clear_eating_state(false, EAT_DURATION));
        assert!(!should_clear_eating_state(true, EAT_DURATION));
        assert!(!should_clear_eating_state(false, 0));
    }
}
