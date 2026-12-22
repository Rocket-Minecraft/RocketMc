use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicI32, Ordering},
};

use rocketmc_data::BlockState;
use rocketmc_data::attributes::Attributes;
use rocketmc_data::data_component_impl::EquipmentSlot;
use rocketmc_data::entity::EntityType;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::java::server::play::SPlayerInput;
use rocketmc_util::math::boundingbox::BoundingBox;
use rocketmc_util::math::{position::BlockPos, vector3::Vector3};

use crate::entity::{
    Entity, EntityBase,
    ageable::{AgeableData, AgeableMob},
    ai::{
        control::{Control, MoveControlTrait, flying_move_control::FlyingMoveControl},
        goal::{
            Controls, Goal, GoalReach, swim::SwimGoal, tempt::TemptGoal,
            water_avoiding_random_flying::WaterAvoidingRandomFlyingGoal,
        },
        pathfinder::Navigator,
    },
    mob::{
        Mob, MobEntity,
        equipment::equip_on_target,
        ghast::{GhastMoveControl, RandomFloatAroundGoal},
    },
    passive::animal::Animal,
    player::Player,
};

const HAPPY_GHAST_PASSENGER_LIMIT: usize = 4;

/// Vanilla `HappyGhast.MAX_STILL_TIMEOUT`: the timeout set while a player is
/// above the ghast, and the cap applied when a passenger mounts.
pub const MAX_STILL_TIMEOUT: i32 = 10;
/// Vanilla `HappyGhast.STILL_TIMEOUT_ON_LOAD_GRACE_PERIOD`: the still timeout
/// does not tick down during the first 60 ticks after the entity loaded.
const STILL_TIMEOUT_LOAD_GRACE_TICKS: i32 = 60;
/// Vanilla `HappyGhast.WANDER_GROUND_DISTANCE`, passed to
/// `Ghast.RandomFloatAroundGoal(this, 16)`.
const WANDER_GROUND_DISTANCE: i32 = 16;
/// Vanilla `HappyGhast.SMALL_RESTRICTION_RADIUS` / `LARGE_RESTRICTION_RADIUS`.
const SMALL_RESTRICTION_RADIUS: i32 = 32;
const LARGE_RESTRICTION_RADIUS: i32 = 64;
/// Vanilla `HappyGhast.RESTRICTION_RADIUS_BUFFER`.
const RESTRICTION_RADIUS_BUFFER: i32 = 16;
/// Vanilla `HappyGhast.FAST_HEALING_TICKS` / `SLOW_HEALING_TICKS`.
const FAST_HEALING_TICKS: i32 = 20;
const SLOW_HEALING_TICKS: i32 = 600;
/// Vanilla `Ghast.GhastMoveControl` scales `FLYING_SPEED` by 5 / 3 for the
/// periodic velocity impulse, and `HappyGhast.travel` uses the same value as
/// the flying travel speed for water, lava and air.
const GHAST_MOVE_ACCELERATION_MULTIPLIER: f64 = 5.0 / 3.0;
/// Vanilla `HappyGhast.getRiddenInput` scales the rider input by
/// `3.9 * FLYING_SPEED`.
const RIDDEN_INPUT_SCALE: f64 = 3.9;
/// Vanilla `HappyGhastTickRidden` yaw lerp factor.
const RIDDEN_TURN_SPEED: f32 = 0.08;

fn is_happy_ghast_tempt_item(_mob: &dyn Mob, stack: &ItemStack) -> bool {
    // Vanilla `HappyGhast.registerGoals` passes
    // `ItemTags.HAPPY_GHAST_TEMPT_ITEMS` (snowballs plus the harnesses) to
    // `TemptGoal.ForNonPathfinders` for every happy ghast: babies, adults and
    // harnessed adults all follow a player holding either item.
    stack
        .item
        .has_tag(&tag::Item::MINECRAFT_HAPPY_GHAST_TEMPT_ITEMS)
}

fn is_baby_ghast(mob: &dyn Mob) -> bool {
    mob.as_ageable().is_some_and(AgeableMob::is_baby)
}

/// The `shouldBeStopped` supplier vanilla passes to the adult happy ghast's
/// `GhastMoveControl`.
fn is_on_still_timeout_for_move_control(mob: &dyn Mob) -> bool {
    mob.cast_any()
        .downcast_ref::<HappyGhastEntity>()
        .is_some_and(HappyGhastEntity::is_on_still_timeout)
}

/// Converts the controlling player's directional buttons and pitch into a local flight vector.
fn passenger_flight_input(input: i8, pitch_degrees: f32) -> Vector3<f64> {
    let forward = f64::from((input & SPlayerInput::FORWARD != 0) as i8)
        - f64::from((input & SPlayerInput::BACKWARD != 0) as i8);
    let strafe = f64::from((input & SPlayerInput::RIGHT != 0) as i8)
        - f64::from((input & SPlayerInput::LEFT != 0) as i8);
    let vertical = f64::from((input & SPlayerInput::JUMP != 0) as i8)
        - f64::from((input & SPlayerInput::SNEAK != 0) as i8);
    let pitch = f64::from(pitch_degrees).to_radians();
    Vector3::new(
        strafe,
        vertical - forward * pitch.sin(),
        forward * pitch.cos(),
    )
}

/// Vanilla `AABB.contains(Vec3)`: strict on the minimum corner, inclusive of
/// the maximum corner.
fn box_contains(box_bounds: &BoundingBox, point: &Vector3<f64>) -> bool {
    point.x > box_bounds.min.x
        && point.x < box_bounds.max.x
        && point.y > box_bounds.min.y
        && point.y < box_bounds.max.y
        && point.z > box_bounds.min.z
        && point.z < box_bounds.max.z
}

/// Vanilla `Mth.wrapDegrees90`: the offset of `angle` from the nearest
/// multiple of 90 degrees, in `[-45, 45)`.
fn wrap_degrees_90(angle: f32) -> f32 {
    let mut normalized = angle % 90.0;
    if normalized >= 45.0 {
        normalized -= 90.0;
    }
    if normalized < -45.0 {
        normalized += 90.0;
    }
    normalized
}

/// Vanilla `Ghast.faceMovementDirection` for a target-less mob: face the
/// current velocity.
fn face_movement_yaw(velocity: Vector3<f64>) -> f32 {
    -(velocity.x.atan2(velocity.z).to_degrees()) as f32
}

/// Vanilla `HappyGhast.HappyGhastFloatGoal`: a `FloatGoal` that is disabled
/// while the ghast is on a still timeout.
struct HappyGhastFloatGoal {
    swim: SwimGoal,
}

impl Goal for HappyGhastFloatGoal {
    fn tick_reach(&self, mob: &dyn Mob, running: bool) -> Option<GoalReach> {
        self.swim.tick_reach(mob, running)
    }

    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        !is_on_still_timeout_for_move_control(mob) && self.swim.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        !is_on_still_timeout_for_move_control(mob) && self.swim.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.swim.start(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.swim.stop(mob);
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.swim.tick(mob);
    }

    fn controls(&self) -> Controls {
        Controls::JUMP
    }
}

/// The adult's wander: vanilla `Ghast.RandomFloatAroundGoal(this, 16)`, a
/// one-shot goal that hands a terrain-aware random target to the move
/// control. Babies skip it (they stroll through the flying navigator like
/// vanilla's brain `RandomStroll.fly`).
struct HappyGhastWanderGoal {
    wander: RandomFloatAroundGoal,
}

impl HappyGhastWanderGoal {
    fn new(mob: &Arc<dyn Mob>) -> Self {
        Self {
            wander: RandomFloatAroundGoal::for_mob(Arc::downgrade(mob), WANDER_GROUND_DISTANCE),
        }
    }
}

impl Goal for HappyGhastWanderGoal {
    fn tick_reach(&self, mob: &dyn Mob, running: bool) -> Option<GoalReach> {
        self.wander.tick_reach(mob, running)
    }

    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        !is_baby_ghast(mob) && self.wander.can_start(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.wander.start(mob);
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.wander.should_continue(mob)
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}

/// The baby's (ghastling's) wander: a navigator-based flying stroll using
/// hover positions, the goal-selector equivalent of vanilla's brain
/// `RandomStroll.fly(1.0F)`.
struct GhastlingStrollGoal {
    stroll: WaterAvoidingRandomFlyingGoal,
}

impl GhastlingStrollGoal {
    const fn new() -> Self {
        Self {
            stroll: WaterAvoidingRandomFlyingGoal::new(1.0),
        }
    }
}

impl Goal for GhastlingStrollGoal {
    fn tick_reach(&self, mob: &dyn Mob, running: bool) -> Option<GoalReach> {
        self.stroll.tick_reach(mob, running)
    }

    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        is_baby_ghast(mob) && self.stroll.can_start(mob)
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        self.stroll.should_continue(mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        self.stroll.start(mob);
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.stroll.stop(mob);
    }

    fn tick(&mut self, mob: &dyn Mob) {
        self.stroll.tick(mob);
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}

/// Vanilla `HappyGhast.HappyGhastLookControl`: while on a still timeout the
/// yaw levels to the nearest axis; otherwise the ghast faces its movement
/// direction (`Ghast.faceMovementDirection`).
struct HappyGhastLookGoal;

impl Goal for HappyGhastLookGoal {
    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        true
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let entity = mob.get_entity();
        if is_on_still_timeout_for_move_control(mob) {
            let yaw = entity.yaw.load();
            let leveled = yaw - wrap_degrees_90(yaw);
            entity.yaw.store(leveled);
            entity.head_yaw.store(leveled);
            return;
        }
        let velocity = entity.velocity.load();
        if velocity.x * velocity.x + velocity.z * velocity.z > 1.0e-4 {
            let yaw = face_movement_yaw(velocity);
            entity.yaw.store(yaw);
            entity.body_yaw.store(yaw);
            entity.head_yaw.store(yaw);
        }
    }

    fn controls(&self) -> Controls {
        Controls::LOOK
    }
}

/// Moves the happy ghast the vanilla way: the adult ticks a careful
/// `Ghast.GhastMoveControl` (velocity impulses, terrain-aware reachability,
/// still-timeout freeze) while the baby ticks a `FlyingMoveControl(180,
/// true)` like vanilla's `babyGhastSetup`. Vanilla swaps the controls in
/// `ageBoundaryReached`; this control delegates based on the live age and
/// resets both sides when the age flips.
struct HappyGhastMoveControl {
    adult: GhastMoveControl,
    baby: FlyingMoveControl,
    was_baby: bool,
}

impl HappyGhastMoveControl {
    fn new() -> Self {
        Self {
            adult: GhastMoveControl::careful(is_on_still_timeout_for_move_control),
            baby: FlyingMoveControl::new(180, true),
            was_baby: false,
        }
    }
}

impl Control for HappyGhastMoveControl {}

impl MoveControlTrait for HappyGhastMoveControl {
    fn tick(&mut self, mob: &dyn Mob) {
        let baby = is_baby_ghast(mob);
        if baby != self.was_baby {
            // Vanilla rebuilds the whole setup on the age boundary; dropping
            // the stale wanted position is the part that matters here.
            self.adult.set_wait();
            self.baby.set_wait();
            self.was_baby = baby;
        }
        if baby {
            self.baby.tick(mob);
        } else {
            self.adult.tick(mob);
        }
    }

    fn set_wanted_position(&mut self, x: f64, y: f64, z: f64, speed_modifier: f64) {
        if self.was_baby {
            self.baby.set_wanted_position(x, y, z, speed_modifier);
        } else {
            self.adult.set_wanted_position(x, y, z, speed_modifier);
        }
    }

    fn set_wait(&mut self) {
        self.adult.set_wait();
        self.baby.set_wait();
    }

    fn has_wanted(&self) -> bool {
        if self.was_baby {
            self.baby.has_wanted()
        } else {
            self.adult.has_wanted()
        }
    }

    fn get_wanted_position(&self) -> Vector3<f64> {
        if self.was_baby {
            self.baby.get_wanted_position()
        } else {
            self.adult.get_wanted_position()
        }
    }
}

/// Represents a Happy Ghast, a passive flying mob.
///
/// Wiki: <https://minecraft.wiki/w/Happy_Ghast>
pub struct HappyGhastEntity {
    pub mob_entity: MobEntity,
    pub ageable_data: AgeableData,
    pub server_still_timeout: AtomicI32,
    pub leash_holder_time: AtomicI32,
    pub is_leash_holder: AtomicBool,
    pub stays_still: AtomicBool,
}

impl HappyGhastEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mut mob_entity = MobEntity::new(entity);
        // Vanilla adults use `Ghast.GhastMoveControl(careful=true, stopped =
        // isOnStillTimeout)`; babies use `FlyingMoveControl(180, true)` with
        // the flying navigator. The hybrid control picks the right one from
        // the live age, so growing up needs no re-registration.
        *mob_entity
            .move_control
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Box::new(HappyGhastMoveControl::new());
        // Vanilla `HappyGhast.BabyFlyingPathNavigation` (flying navigation,
        // no doors, can float, 48-block required path length). Adults keep it
        // too: vanilla's adult navigation is the unused ground navigation,
        // and no adult goal navigates.
        let navigator = mob_entity
            .navigator
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *navigator = Navigator::flying();
        navigator.set_can_open_doors(false);
        navigator.set_can_float(true);
        navigator.set_required_path_length(48.0);
        let happy_ghast = Self {
            mob_entity,
            ageable_data: AgeableData::default(),
            server_still_timeout: AtomicI32::new(0),
            leash_holder_time: AtomicI32::new(0),
            is_leash_holder: AtomicBool::new(false),
            stays_still: AtomicBool::new(false),
        };
        let mob_arc = Arc::new(happy_ghast);
        let mob_dyn: Arc<dyn Mob> = mob_arc.clone();

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            // Vanilla `HappyGhast.registerGoals` priorities: 3 float (swim),
            // 4 tempt (non-pathfinder), 5 random float around. The baby
            // additionally strolls through the flying navigator, like the
            // brain's `RandomStroll.fly`.
            goal_selector.add_goal(
                3,
                Box::new(HappyGhastFloatGoal {
                    swim: SwimGoal::default(),
                }),
            );
            goal_selector.add_goal(
                4,
                Box::new(TemptGoal::for_non_pathfinders(
                    1.0,
                    is_happy_ghast_tempt_item,
                    false,
                    7.0,
                )),
            );
            goal_selector.add_goal(5, Box::new(HappyGhastWanderGoal::new(&mob_dyn)));
            goal_selector.add_goal(6, Box::new(GhastlingStrollGoal::new()));
            goal_selector.add_goal(7, Box::new(HappyGhastLookGoal));
        };

        mob_arc
    }

    pub fn set_server_still_timeout(&self, timeout: i32) {
        self.server_still_timeout.store(timeout, Ordering::Relaxed);
        self.sync_stay_still_flag();
    }

    #[must_use]
    pub fn is_on_still_timeout(&self) -> bool {
        self.stays_still.load(Ordering::Relaxed)
            || self.server_still_timeout.load(Ordering::Relaxed) > 0
    }

    fn set_leash_holder(&self, is_leash_holder: bool) {
        if self
            .is_leash_holder
            .swap(is_leash_holder, Ordering::Relaxed)
            == is_leash_holder
        {
            return;
        }
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::happy_ghast::IS_LEASH_HOLDER,
            is_leash_holder,
        );
    }

    fn sync_stay_still_flag(&self) {
        let stays_still = self.server_still_timeout.load(Ordering::Relaxed) > 0;
        if self.stays_still.swap(stays_still, Ordering::Relaxed) == stays_still {
            return;
        }
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::happy_ghast::STAYS_STILL,
            stays_still,
        );
    }

    fn has_harness(&self) -> bool {
        let body = self
            .mob_entity
            .living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&EquipmentSlot::BODY);
        !body.is_empty() && body.item.has_tag(&tag::Item::MINECRAFT_HARNESSES)
    }

    fn passenger_count(&self) -> usize {
        self.get_entity()
            .passengers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Vanilla `HappyGhast.scanPlayerAboveGhast`: any non-spectator player
    /// whose root vehicle is not itself a happy ghast, positioned inside the
    /// box from the ghast's back up to half its height above, keeps the ghast
    /// on a still timeout (it becomes a platform).
    fn scan_player_above_ghast(&self) -> bool {
        let entity = self.get_entity();
        let ghast_box = entity.bounding_box.load();
        let y_size = ghast_box.max.y - ghast_box.min.y;
        let detection_box = BoundingBox::new(
            Vector3::new(
                ghast_box.min.x - 1.0,
                ghast_box.max.y - 1.0e-5,
                ghast_box.min.z - 1.0,
            ),
            Vector3::new(
                ghast_box.max.x + 1.0,
                ghast_box.max.y + y_size / 2.0,
                ghast_box.max.z + 1.0,
            ),
        );
        let world = entity.world.load();
        let search_range = detection_box.get_average_side_length();
        world
            .get_nearby_players(entity.pos.load(), search_range + 2.0)
            .into_iter()
            .any(|player| {
                if player.get_entity().is_spectator() {
                    return false;
                }
                // The root vehicle's position must be inside the box, and a
                // happy ghast stacked on another one never freezes its mount.
                // `successors` walks the vehicle chain to its root without
                // moving the option out from under us.
                let root = std::iter::successors(player.get_entity().get_vehicle(), |vehicle| {
                    vehicle.get_entity().get_vehicle()
                })
                .last();
                let Some(root) = root else {
                    return box_contains(&detection_box, &player.get_entity().pos.load());
                };
                root.get_entity().entity_type != &EntityType::HAPPY_GHAST
                    && box_contains(&detection_box, &root.get_entity().pos.load())
            })
    }

    /// Vanilla `HappyGhast.checkRestriction`: keep a home around the current
    /// position (radius 64 for an unharnessed adult, 32 otherwise) unless
    /// leashed or carrying passengers.
    fn check_restriction(&self) {
        let entity = self.get_entity();
        if entity.get_leash_holder().is_some() || entity.has_passengers() {
            return;
        }
        let radius = if !self.is_baby() && !self.has_harness() {
            LARGE_RESTRICTION_RADIUS
        } else {
            SMALL_RESTRICTION_RADIUS
        };
        let mob_entity = &self.mob_entity;
        let block_pos = entity.block_pos.load();
        let needs_refresh = !mob_entity.has_position_target()
            || mob_entity
                .position_target
                .load()
                .squared_distance(&block_pos)
                >= (radius + RESTRICTION_RADIUS_BUFFER).pow(2)
            || mob_entity.position_target_range.load(Ordering::Relaxed) != radius;
        if needs_refresh {
            mob_entity.set_home_to(block_pos, radius);
        }
    }

    /// Vanilla `Entity.isInClouds`: inside the 4-block-thick cloud layer.
    fn is_in_clouds(&self) -> bool {
        let entity = self.get_entity();
        let Some(cloud_bottom) = self.get_entity().world.load().dimension.cloud_height else {
            return false;
        };
        let position = entity.pos.load();
        let height = f64::from(entity.entity_dimension.load().height);
        position.y + height >= f64::from(cloud_bottom)
            && position.y <= f64::from(cloud_bottom) + 4.0
    }

    fn update_leash_holder_state(&self) {
        let entity = self.get_entity();
        let world = entity.world.load();
        let has_leashed_mobs = world
            .get_nearby_entities(entity.pos.load(), 32.0)
            .values()
            .any(|other| {
                other
                    .get_entity()
                    .get_leash_holder()
                    .is_some_and(|holder| holder.get_entity().entity_uuid == entity.entity_uuid)
            });
        let time = if has_leashed_mobs {
            20
        } else {
            self.leash_holder_time
                .load(Ordering::Relaxed)
                .saturating_sub(1)
        };
        self.leash_holder_time.store(time, Ordering::Relaxed);
        self.set_leash_holder(time > 0);
    }
}

impl AgeableMob for HappyGhastEntity {
    fn get_ageable_data(&self) -> &AgeableData {
        &self.ageable_data
    }

    // Vanilla `babyGhastSetup` (reached through `ageBoundaryReached` and the
    // age set while loading) also clears the still timeout. The move control
    // and goals switch sides on their own from the live age.
    fn age_boundary_reached(&self) {
        if self.is_baby() {
            self.set_server_still_timeout(0);
        }
    }
}

impl Animal for HappyGhastEntity {
    fn is_food(&self, item_stack: &ItemStack) -> bool {
        item_stack
            .item
            .has_tag(&tag::Item::MINECRAFT_HAPPY_GHAST_FOOD)
    }
}

impl Mob for HappyGhastEntity {
    fn additional_tick_movement(&self) -> f64 {
        // Include the full vanilla pre-travel acceleration in the conservative
        // entity-island reach: the GhastMoveControl impulse (FLYING_SPEED *
        // 5 / 3) covers the baby's FlyingMoveControl displacement and a
        // mounted player's input as well.
        self.mob_entity
            .living_entity
            .get_attribute_value(&Attributes::FLYING_SPEED)
            .max(0.0)
            * GHAST_MOVE_ACCELERATION_MULTIPLIER
    }

    fn mob_support_quad_leash_as_holder(&self) -> bool {
        true
    }

    fn can_dispenser_equip_into_slot(
        &self,
        slot: &rocketmc_data::data_component_impl::EquipmentSlot,
    ) -> bool {
        *slot == rocketmc_data::data_component_impl::EquipmentSlot::BODY
    }

    fn should_stay_close_to_leash_holder(&self) -> bool {
        false
    }

    /// Vanilla `HappyGhast` steps silently.
    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {}

    fn as_ageable(&self) -> Option<&dyn AgeableMob> {
        Some(self)
    }

    fn as_animal(&self) -> Option<&dyn Animal> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        nbt.put_int(
            "still_timeout",
            self.server_still_timeout.load(Ordering::Relaxed),
        );
        nbt.put_int(
            "leash_holder_time",
            self.leash_holder_time.load(Ordering::Relaxed),
        );
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        if let Some(timeout) = nbt.get_int("still_timeout") {
            self.set_server_still_timeout(timeout.max(0));
        }
        if let Some(timeout) = nbt.get_int("leash_holder_time") {
            self.leash_holder_time
                .store(timeout.max(0), Ordering::Relaxed);
            self.set_leash_holder(timeout > 0);
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        self.update_leash_holder_state();

        // Vanilla `HappyGhast.tick`: the still timeout only ticks down after
        // the 60-tick load grace period, and any player above the ghast
        // refreshes it to `MAX_STILL_TIMEOUT`.
        let entity = self.get_entity();
        let timeout = self.server_still_timeout.load(Ordering::Relaxed);
        if timeout > 0 {
            if entity.tick_count.load(Ordering::Relaxed) > STILL_TIMEOUT_LOAD_GRACE_TICKS {
                self.set_server_still_timeout(timeout - 1);
            } else {
                self.sync_stay_still_flag();
            }
        }
        if self.scan_player_above_ghast() {
            self.set_server_still_timeout(MAX_STILL_TIMEOUT);
        }

        // Vanilla `customServerAiStep` keeps the wander home around the ghast.
        self.check_restriction();

        // Vanilla `continuousHeal`: one health every 20 ticks in rain or the
        // cloud layer, otherwise every 600 ticks.
        if entity.is_alive() {
            let living = &self.mob_entity.living_entity;
            let current_health = living.health.load();
            let max_health = living.get_max_health();
            if current_health < max_health {
                let world = entity.world.load();
                let tick_count = entity.tick_count.load(Ordering::Relaxed);
                let fast_healing =
                    self.is_in_clouds() || world.is_raining_at(&entity.block_pos.load());
                let heal_interval = if fast_healing {
                    FAST_HEALING_TICKS
                } else {
                    SLOW_HEALING_TICKS
                };
                if tick_count % heal_interval == 0 {
                    living.heal(1.0);
                }
            }
        }
    }

    fn mob_init_data_tracker(&self) {
        let entity = self.get_entity();
        let is_baby = entity.age.load(Ordering::Relaxed) < 0;
        if is_baby {
            entity.set_synced_data(rocketmc_data::tracked_data::happy_ghast::BABY_ID, true);
        }
        entity.set_synced_data(
            rocketmc_data::tracked_data::happy_ghast::IS_LEASH_HOLDER,
            self.is_leash_holder.load(Ordering::Relaxed),
        );
        entity.set_synced_data(
            rocketmc_data::tracked_data::happy_ghast::STAYS_STILL,
            self.stays_still.load(Ordering::Relaxed),
        );
    }

    fn mob_interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        // Snowballs feed ghastlings (vanilla `Animal.mobInteract`'s age-up
        // path, including the forced-age eating particles). Happy Ghasts do
        // not breed, so adult interactions must not route through
        // `Animal::animal_interact`.
        if self.is_baby() && self.is_food(item_stack) && self.animal_interact(player, item_stack) {
            return true;
        }

        if item_stack.item.has_tag(&tag::Item::MINECRAFT_HARNESSES)
            && !self.has_harness()
            && equip_on_target(self, player, item_stack)
        {
            return true;
        }

        if self.has_harness()
            && item_stack.is_empty()
            && !player.get_entity().is_sneaking()
            && player.can_control_vehicle()
            && !player.get_entity().has_vehicle()
            && self.passenger_count() < HAPPY_GHAST_PASSENGER_LIMIT
            && let Some(vehicle) = player.world().get_entity_by_id(self.get_entity().entity_id)
            && let Some(passenger) = player.world().get_player_by_id(player.entity_id())
        {
            self.get_entity()
                .add_passenger(vehicle, passenger as Arc<dyn EntityBase>);
            return true;
        }

        self.mob_entity
            .mob_interact(player, item_stack, self.can_be_leashed())
    }

    fn on_climbable(&self) -> bool {
        false
    }

    fn get_mob_gravity(&self) -> f64 {
        0.0
    }

    fn omnidirectional_air_mover(&self) -> bool {
        true
    }

    fn mob_controlling_passenger(&self) -> Option<Arc<dyn EntityBase>> {
        // Vanilla `HappyGhast.getControllingPassenger`: a harnessed, non-baby
        // ghast that is not on a still timeout is controlled by its first
        // player passenger.
        if !self.has_harness() || self.is_on_still_timeout() || self.is_baby() {
            return None;
        }
        let passenger = self.mob_entity.first_passenger()?;
        let player = passenger.get_player()?;
        player.can_control_vehicle().then_some(passenger)
    }

    fn mob_travel_when_controlled(&self) -> bool {
        true
    }

    fn travel(&self, caller: &dyn EntityBase) -> bool {
        let entity = self.get_entity();
        let living = &self.mob_entity.living_entity;

        // Vanilla: the careful GhastMoveControl zeroes the velocity and waits
        // while a player is above, so the ghast holds perfectly still.
        if self.is_on_still_timeout() {
            entity.velocity.store(Vector3::default());
            return true;
        }

        // Vanilla `HappyGhast.travel`: every flying speed is
        // `FLYING_SPEED * 5 / 3` for water, lava and air.
        let flying_speed = living.get_attribute_value(&Attributes::FLYING_SPEED);
        let travel_speed = flying_speed * GHAST_MOVE_ACCELERATION_MULTIPLIER;

        if let Some(passenger) = self.mob_controlling_passenger()
            && let Some(player) = passenger.get_player()
        {
            // Vanilla `tickRidden` lerps the yaw toward the rider's and takes
            // their pitch; `getRiddenInput` scales the rider input by
            // `3.9 * FLYING_SPEED`.
            let input = player.last_input.load(Ordering::Relaxed);
            let pitch = player.get_entity().pitch.load();
            let target_yaw = player.get_entity().yaw.load();
            let yaw_diff = rocketmc_util::math::wrap_degrees(target_yaw - entity.yaw.load());
            let yaw = entity.yaw.load() + yaw_diff * RIDDEN_TURN_SPEED;
            // Vanilla `tickRidden` also snaps body and head rotation to it.
            entity.yaw.store(yaw);
            entity.body_yaw.store(yaw);
            entity.head_yaw.store(yaw);
            entity.pitch.store(pitch);
            living
                .movement_input
                .store(passenger_flight_input(input, pitch) * (RIDDEN_INPUT_SCALE * flying_speed));
        }

        // The adult's GhastMoveControl adds velocity impulses directly (the
        // movement input stays zero); a player driver replaces the input above
        // using the protocol's current input flags; the baby's
        // FlyingMoveControl populates the input itself.
        living.travel_flying_with_speed(caller, travel_speed, travel_speed, travel_speed);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{box_contains, passenger_flight_input, wrap_degrees_90};
    use rocketmc_protocol::java::server::play::SPlayerInput;
    use rocketmc_util::math::boundingbox::BoundingBox;
    use rocketmc_util::math::vector3::Vector3;

    #[test]
    fn rider_flight_input_maps_forward_and_vertical_controls() {
        let forward = passenger_flight_input(SPlayerInput::FORWARD, 0.0);
        assert!((forward.z - 1.0).abs() < f64::EPSILON);
        assert!(forward.x.abs() < f64::EPSILON);
        assert!(forward.y.abs() < f64::EPSILON);

        let up = passenger_flight_input(SPlayerInput::JUMP, 0.0);
        assert_eq!(up.y, 1.0);
        let down = passenger_flight_input(SPlayerInput::SNEAK, 0.0);
        assert_eq!(down.y, -1.0);
    }

    #[test]
    fn rider_pitch_aims_forward_flight_up_or_down() {
        let looking_up = passenger_flight_input(SPlayerInput::FORWARD, -45.0);
        let looking_down = passenger_flight_input(SPlayerInput::FORWARD, 45.0);
        assert!(looking_up.y > 0.0);
        assert!(looking_down.y < 0.0);
    }

    #[test]
    fn wrap_degrees_90_snaps_to_the_nearest_quarter_turn() {
        assert!((wrap_degrees_90(10.0) - 10.0).abs() < f32::EPSILON);
        assert!((wrap_degrees_90(95.0) - 5.0).abs() < f32::EPSILON);
        assert!((wrap_degrees_90(-95.0) + 5.0).abs() < f32::EPSILON);
        // 60 degrees is 30 degrees past the 90-degree axis, so it snaps back.
        assert!((wrap_degrees_90(60.0) - (-30.0)).abs() < f32::EPSILON);
        // 10 degrees off the axis minus 10 degrees lands exactly on the axis.
        let yaw = 100.0;
        assert!(
            (yaw - wrap_degrees_90(yaw) - 90.0).abs() < f32::EPSILON,
            "yaw - wrapDegrees90(yaw) must be the nearest multiple of 90"
        );
    }

    #[test]
    fn box_contains_matches_vanilla_aabb_semantics() {
        let bounds = BoundingBox::new(Vector3::new(0.0, 0.0, 0.0), Vector3::new(4.0, 4.0, 4.0));
        assert!(box_contains(&bounds, &Vector3::new(2.0, 2.0, 2.0)));
        assert!(!box_contains(&bounds, &Vector3::new(5.0, 2.0, 2.0)));
        assert!(!box_contains(&bounds, &Vector3::new(-1.0, 2.0, 2.0)));
    }
}
