use std::sync::{
    Arc, Weak,
    atomic::{AtomicBool, AtomicI32, Ordering},
};

use crossbeam::atomic::AtomicCell;
use rand::RngExt;
use rocketmc_data::block_properties::TurtleEggLikeProperties;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::sound::Sound;
use rocketmc_data::sound::SoundCategory;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_data::world::WorldEvent;
use rocketmc_data::{Block, BlockState};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::world::BlockFlags;

use crate::block::blocks::turtle_egg::TurtleEggBlock;
use crate::entity::ai::pathfinder::NavigatorGoal;
use crate::entity::{
    Entity, EntityBase,
    ageable::{AgeableData, AgeableMob},
    ai::goal::{
        Controls, Goal, ParentHandle,
        breed::BreedGoal,
        escape_danger::EscapeDangerGoal,
        look_around::RandomLookAroundGoal,
        look_at_entity::LookAtEntityGoal,
        move_to_target_pos::{MoveToTargetPos, MoveToTargetPosGoal},
        swim::SwimGoal,
        tempt::TemptGoal,
        try_find_water::TryFindWaterGoal,
        wander_around::WanderAroundGoal,
    },
    mob::{Mob, MobEntity},
    passive::animal::Animal,
    player::Player,
};
use crate::world::World;

const TEMPT_ITEMS: &[&Item] = &[&Item::SEAGRASS];

/// Turtle is prey for wolves and cats.
pub fn is_baby_on_land(mob: &dyn Mob) -> bool {
    mob.as_ageable().is_some_and(AgeableMob::is_baby) && !mob.get_entity().is_in_water()
}

pub struct TurtleEntity {
    pub mob_entity: MobEntity,
    pub ageable_data: AgeableData,
    pub has_egg: AtomicBool,
    pub laying_egg: AtomicBool,
    /// Vanilla `Turtle.homePos`: the beach the turtle returns to to lay its eggs.
    home_pos: AtomicCell<Option<BlockPos>>,
    /// Vanilla `layEggCounter`: 0 when not laying, counts ticks while laying.
    lay_egg_counter: AtomicI32,
}

impl TurtleEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let turtle = Self {
            mob_entity,
            ageable_data: AgeableData::default(),
            has_egg: AtomicBool::new(false),
            laying_egg: AtomicBool::new(false),
            home_pos: AtomicCell::new(None),
            lay_egg_counter: AtomicI32::new(0),
        };
        let mob_arc = Arc::new(turtle);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(TryFindWaterGoal::new()));
            goal_selector.add_goal(1, Box::new(SwimGoal::default()));
            goal_selector.add_goal(2, EscapeDangerGoal::new(1.2));
            goal_selector.add_goal(3, BreedGoal::new(1.0));
            goal_selector.add_goal(3, Box::new(TurtleLayEggGoal::new()));
            goal_selector.add_goal(4, Box::new(TemptGoal::new(1.1, TEMPT_ITEMS, false)));
            goal_selector.add_goal(5, Box::new(TurtleGoHomeGoal::default()));
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 6.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));
        };

        mob_arc
    }

    #[must_use]
    pub fn has_egg(&self) -> bool {
        self.has_egg.load(Ordering::Relaxed)
    }

    pub fn set_has_egg(&self, has_egg: bool) {
        self.has_egg.store(has_egg, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(rocketmc_data::tracked_data::turtle::HAS_EGG, has_egg);
    }

    #[must_use]
    pub fn is_laying_egg(&self) -> bool {
        self.laying_egg.load(Ordering::Relaxed)
    }

    pub fn set_laying_egg(&self, laying_egg: bool) {
        // Vanilla `Turtle.setLayingEgg`: starting/stopping always resets the counter.
        self.lay_egg_counter
            .store(i32::from(laying_egg), Ordering::Relaxed);
        self.laying_egg.store(laying_egg, Ordering::Relaxed);
        let entity = self.get_entity();
        entity.set_synced_data(rocketmc_data::tracked_data::turtle::LAYING_EGG, laying_egg);
    }
}

impl TurtleEntity {
    /// Vanilla `Turtle.getHomePos` / `setHomePos`.
    #[must_use]
    pub fn home_pos(&self) -> Option<BlockPos> {
        self.home_pos.load()
    }

    pub fn set_home_pos(&self, pos: BlockPos) {
        self.home_pos.store(Some(pos));
    }

    fn is_home_within(&self, distance: f64) -> bool {
        self.home_pos().is_some_and(|home| {
            home.to_centered_f64()
                .squared_distance_to_vec(&self.get_entity().pos.load())
                < distance * distance
        })
    }
}

impl AgeableMob for TurtleEntity {
    fn get_ageable_data(&self) -> &AgeableData {
        &self.ageable_data
    }
}

impl Animal for TurtleEntity {
    /// Vanilla `Turtle.getBreedOffspring` is null: breeding makes the mother carry an egg.
    fn spawns_offspring(&self) -> bool {
        false
    }

    fn on_bred_without_offspring(&self, _brain: Option<&mut crate::entity::ai::brain::BrainState>) {
        self.set_has_egg(true);
    }

    /// Vanilla `TurtleBreedGoal.canUse`: a turtle already carrying an egg doesn't breed.
    fn can_mate(&self, _partner: &dyn EntityBase) -> bool {
        !self.has_egg()
    }

    fn is_food(&self, item_stack: &ItemStack) -> bool {
        item_stack.item.has_tag(&tag::Item::MINECRAFT_TURTLE_FOOD)
            || item_stack.item == &Item::SEAGRASS
    }
}

impl Mob for TurtleEntity {
    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        let sound = if self.get_entity().age.load(Ordering::Relaxed) < 0 {
            Sound::EntityTurtleShambleBaby
        } else {
            Sound::EntityTurtleShamble
        };
        self.play_entity_sound(sound, 0.15, 1.0);
    }

    fn mob_play_swim_sound(&self, volume: f32) {
        self.play_default_swim_sound(volume * 1.5);
    }

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_bool("HasEgg", self.has_egg());
        if let Some(home) = self.home_pos() {
            nbt.put_int("HomePosX", home.0.x);
            nbt.put_int("HomePosY", home.0.y);
            nbt.put_int("HomePosZ", home.0.z);
        }
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(has_egg) = nbt.get_bool("HasEgg") {
            self.set_has_egg(has_egg);
        }
        if let (Some(x), Some(y), Some(z)) = (
            nbt.get_int("HomePosX"),
            nbt.get_int("HomePosY"),
            nbt.get_int("HomePosZ"),
        ) {
            self.set_home_pos(BlockPos::new(x, y, z));
        }
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        let entity = self.get_entity();
        // Vanilla `finalizeSpawn` sets the home to the spawn position.
        if self.home_pos().is_none() {
            self.set_home_pos(entity.block_pos.load());
        }

        // Vanilla `Turtle.aiStep`: while laying, dig particles + sound every 5 ticks on sand.
        let counter = self.lay_egg_counter.load(Ordering::Relaxed);
        if entity.is_alive() && self.is_laying_egg() && counter >= 1 && counter % 5 == 0 {
            let world = entity.world.load();
            let pos = entity.block_pos.load();
            if TurtleEggBlock::on_sand(world.as_ref(), &pos) {
                let below = world.get_block_state_id(&pos.down());
                world.sync_world_event(
                    WorldEvent::ParticlesAndSoundDestroyBlock,
                    pos,
                    i32::from(below.as_u16()),
                );
            }
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    /// Vanilla `Turtle.travel` in water: a fixed 0.1 acceleration along the move input
    /// and 0.9 drag, instead of the generic mob water travel (which scales with the
    /// movement-speed attribute and left turtles crawling/jittering when swimming).
    ///
    /// Vanilla's extra -0.005 sink is cancelled by the +0.005 its `TurtleMoveControl`
    /// adds while in water, so no vertical bias is applied here.
    fn travel(&self, caller: &dyn EntityBase) -> bool {
        let entity = self.get_entity();
        if !entity.is_in_water() {
            return false;
        }
        let living = &self.mob_entity.living_entity;
        entity.update_velocity_from_input(living.movement_input.load(), 0.1);
        living.make_move(caller);
        entity.velocity.store(entity.velocity.load() * 0.9);
        true
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if is_baby {
            entity.set_synced_data(rocketmc_data::tracked_data::turtle::DATA_BABY_ID, true);
        }
        entity.set_synced_data(rocketmc_data::tracked_data::turtle::HAS_EGG, self.has_egg());
        entity.set_synced_data(
            rocketmc_data::tracked_data::turtle::LAYING_EGG,
            self.is_laying_egg(),
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        self.animal_interact(player, item_stack)
    }
}

/// Target selector for `TurtleLayEggGoal`: sand with air above it.
struct LayEggTarget;

impl MoveToTargetPos for LayEggTarget {
    fn is_target_pos(&self, world: Arc<World>, block_pos: BlockPos) -> bool {
        world.get_block(&block_pos.up()) == &Block::AIR
            && TurtleEggBlock::is_sand(world.as_ref(), &block_pos)
    }
}

/// Vanilla `Turtle.TurtleLayEggGoal`: a turtle carrying an egg walks to sand near its home,
/// digs for 200 ticks and places 1-4 turtle eggs.
struct TurtleLayEggGoal {
    inner: MoveToTargetPosGoal<LayEggTarget>,
    _target: Box<LayEggTarget>,
}

impl TurtleLayEggGoal {
    fn new() -> Self {
        let target = Box::new(LayEggTarget);
        let mut inner = MoveToTargetPosGoal::with_default(ParentHandle::none(), 1.0, 16);
        // SAFETY: `target` is boxed, so its address stays fixed for as long as the goal owns it.
        inner.move_to_target_pos = unsafe { ParentHandle::new(&*target) };
        Self {
            inner,
            _target: target,
        }
    }

    fn turtle(mob: &dyn Mob) -> Option<&TurtleEntity> {
        mob.cast_any().downcast_ref::<TurtleEntity>()
    }
}

impl Goal for TurtleLayEggGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        Self::turtle(mob).is_some_and(|t| t.has_egg() && t.is_home_within(9.0))
            && self.inner.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.inner.should_continue(mob)
            && Self::turtle(mob).is_some_and(|t| t.has_egg() && t.is_home_within(9.0))
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.inner.start(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        if let Some(turtle) = Self::turtle(mob)
            && turtle.is_laying_egg()
        {
            turtle.set_laying_egg(false);
        }
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.inner.tick(mob);
        let Some(turtle) = Self::turtle(mob) else {
            return;
        };
        let entity = turtle.get_entity();
        if entity.is_in_water() || !self.inner.is_reached_target() {
            return;
        }

        let counter = turtle.lay_egg_counter.load(Ordering::Relaxed);
        if counter < 1 {
            turtle.set_laying_egg(true);
        } else if counter > 200 {
            let world = entity.world.load();
            let egg_pos = self.inner.target_pos.up();
            world.play_sound_fine(
                Sound::EntityTurtleLayEgg,
                SoundCategory::Blocks,
                &entity.block_pos.load().to_centered_f64(),
                0.3,
                0.9 + rand::random::<f32>() * 0.2,
            );
            let mut props = TurtleEggLikeProperties::default(&Block::TURTLE_EGG);
            props.eggs = mob.get_random().random_range(1..=4);
            world.set_block_state(
                &egg_pos,
                props.to_state_id(&Block::TURTLE_EGG),
                BlockFlags::NOTIFY_ALL,
            );
            // Vanilla `TurtleEggBlock.onPlace`: bone-meal style particles for a new egg.
            world.sync_world_event(WorldEvent::ParticlesTurtleEggPlacement, egg_pos, 15);
            turtle.set_has_egg(false);
            turtle.set_laying_egg(false);
            // Vanilla `setInLoveTime(600)`.
            turtle.mob_entity.set_love_ticks(600, None);
        }

        if turtle.is_laying_egg() {
            turtle.lay_egg_counter.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn should_run_every_tick(&self) -> bool {
        self.inner.should_run_every_tick()
    }

    fn controls(&self) -> Controls {
        self.inner.controls()
    }
}

/// Simplified vanilla `Turtle.TurtleGoHomeGoal`: carrying an egg (or, rarely, wandering too far
/// away) sends the turtle back toward its home beach.
#[derive(Default)]
struct TurtleGoHomeGoal {
    stuck_ticks: i32,
    close_ticks: i32,
}

impl Goal for TurtleGoHomeGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        let Some(turtle) = mob.cast_any().downcast_ref::<TurtleEntity>() else {
            return false;
        };
        if turtle.is_baby() {
            return false;
        }
        if turtle.has_egg() {
            return !turtle.is_home_within(7.0);
        }
        mob.get_random().random_range(0..700) == 0 && !turtle.is_home_within(64.0)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        mob.cast_any()
            .downcast_ref::<TurtleEntity>()
            .is_some_and(|t| !t.is_home_within(7.0))
            && self.stuck_ticks <= 600
            && self.close_ticks <= 600
    }

    fn start(&mut self, _mob: &dyn Mob) {
        self.stuck_ticks = 0;
        self.close_ticks = 0;
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(turtle) = mob.cast_any().downcast_ref::<TurtleEntity>() else {
            return;
        };
        let Some(home) = turtle.home_pos() else {
            return;
        };
        if turtle.is_home_within(16.0) {
            self.close_ticks += 1;
        }
        if !mob.is_navigator_idle() {
            return;
        }

        // Head for the home beach in hops of at most 16 blocks.
        let pos = turtle.get_entity().pos.load();
        let center = home.to_centered_f64();
        let delta = Vector3::new(center.x - pos.x, 0.0, center.z - pos.z);
        let length = delta.x.hypot(delta.z);
        if length < 1.0 {
            self.stuck_ticks += 40;
            return;
        }
        let hop = length.min(16.0) / length;
        let destination = Vector3::new(pos.x + delta.x * hop, center.y, pos.z + delta.z * hop);
        let steered = mob.get_mob_entity().steered();
        let mut navigator = steered.navigator();
        navigator.set_progress(NavigatorGoal {
            current_progress: pos,
            destination,
            speed: 1.0,
        });
        self.stuck_ticks += 1;
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}
