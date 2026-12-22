use std::sync::{
    Arc, Weak,
    atomic::{AtomicI32, Ordering},
};

use rand::RngExt;

use rocketmc_data::Block;
use rocketmc_data::BlockState;
use rocketmc_data::entity::EntityStatus;
use rocketmc_data::entity::EntityType;
use rocketmc_data::particle::Particle;
use rocketmc_data::sound::Sound;
use rocketmc_data::sound::SoundCategory;
use rocketmc_data::tag::{self, Taggable};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::bedrock::server::actor_event::ActorEventID;
use rocketmc_util::math::position::BlockPos;
use rocketmc_world::world::BlockFlags;

use crate::entity::ageable::AgeableMob;
use crate::entity::ai::behavior::hunting::{self, Hunt};
use crate::entity::ai::target_match::TargetMatch;
use crate::entity::custom_sound::CustomSound;
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        Controls, Goal, look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal,
        melee_attack::MeleeAttackGoal, swim::SwimGoal, wander_around::WanderAroundGoal,
    },
    mob::{
        Mob, MobEntity,
        patrol::{LongDistancePatrolGoal, PatrolData, PatrollingMonster},
        raider::{
            self, HoldGroundAttackGoal, PathfindToRaidGoal, Raider, RaiderCelebrationGoal,
            RaiderData, RaiderMoveThroughVillageGoal,
        },
    },
};

const RAVAGER_HUNTS: &[Hunt] = &[
    Hunt::new(3, TargetMatch::Type(&EntityType::PLAYER), true),
    Hunt::new(4, TargetMatch::VILLAGER_LIKE, true).only_mobs(is_adult),
    Hunt::new(4, TargetMatch::Type(&EntityType::IRON_GOLEM), true),
];

fn is_adult(mob: &dyn Mob) -> bool {
    !mob.as_ageable().is_some_and(AgeableMob::is_baby)
}

/// Vanilla `Ravager.RoarGoal`: on first acquiring a target the ravager roars
/// for 40 ticks (entity event 69 + roar sound), holds position, then damages
/// and knocks back every living entity within 3 blocks — except fellow
/// raiders and other ravagers.
struct RoarGoal {
    roar_ticks: i32,
    roared: bool,
}

/// Vanilla roar: 40 ticks, 3-block radius, knockback + damage mid-roar.
const ROAR_DURATION: i32 = 40;
const ROAR_RADIUS: f64 = 3.0;
const ROAR_KNOCKBACK: f64 = 0.6;
const ROAR_DAMAGE: f32 = 6.0;
const STUN_DURATION: i32 = 40;

const fn roar_should_continue(ticks_remaining: i32) -> bool {
    ticks_remaining > 0
}

const fn next_stun_tick(ticks: i32) -> (i32, bool) {
    let next = if ticks > 1 { ticks - 1 } else { 0 };
    (next, next == 0 && ticks > 0)
}

/// Vanilla `Ravager.aiStep` tramples crops/leaves every 5 ticks (mobGriefing).
const TRAMPLE_INTERVAL: i32 = 5;

impl Goal for RoarGoal {
    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if self.roar_ticks > 0 {
            return false;
        }
        let has_target = mob.get_mob_entity().get_target().is_some();
        if has_target {
            // Roar once per fight; reset the latch when the fight is over.
            if !self.roared {
                self.roared = true;
                return true;
            }
        } else {
            self.roared = false;
        }
        false
    }

    fn start(&mut self, mob: &dyn Mob) {
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        let world = entity.world.load();
        self.roar_ticks = ROAR_DURATION;
        mob_entity.steered().navigator().stop();
        world.play_sound_fine(
            Sound::EntityRavagerRoar,
            SoundCategory::Hostile,
            &entity.pos.load(),
            1.0,
            1.0,
        );
        if !entity.is_silent() {
            world.play_bedrock_level_sound("mob.ravager.roar", &entity.pos.load(), 0);
        }
        world.send_entity_status(entity, EntityStatus::RavagerRoared, ActorEventID::None);
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        roar_should_continue(self.roar_ticks)
    }

    fn tick(&mut self, mob: &dyn Mob) {
        if self.roar_ticks > 0 {
            self.roar_ticks -= 1;
        }
        if self.roar_ticks != ROAR_DURATION / 2 {
            return;
        }
        // Vanilla: mid-roar AOE knockback + damage within 3 blocks.
        let mob_entity = mob.get_mob_entity();
        let entity = &mob_entity.living_entity.entity;
        let world = entity.world.load();
        let pos = entity.pos.load();
        for (uuid, nearby) in world.get_nearby_entities(pos, ROAR_RADIUS) {
            if uuid == entity.entity_uuid || nearby.get_living_entity().is_none() {
                continue;
            }
            // Fellow raiders and other ravagers are spared, like vanilla.
            if nearby
                .get_entity()
                .entity_type
                .has_tag(&tag::EntityType::MINECRAFT_RAIDERS)
                || nearby.get_entity().entity_type == &EntityType::RAVAGER
            {
                continue;
            }
            let target_pos = nearby.get_entity().pos.load();
            let dx = target_pos.x - pos.x;
            let dz = target_pos.z - pos.z;
            let dd = (dx * dx + dz * dz).max(0.1);
            nearby
                .get_entity()
                .apply_knockback(ROAR_KNOCKBACK, dx / dd, dz / dd, Some(entity));
            // `caller` is the victim; the ravager is both source and cause so
            // the death message reads "<victim> was slain by Ravager".
            nearby.damage_with_context(
                nearby.as_ref(),
                ROAR_DAMAGE,
                rocketmc_data::damage::DamageType::MOB_ATTACK,
                None,
                Some(entity as &dyn crate::entity::EntityBase),
                Some(entity as &dyn crate::entity::EntityBase),
            );
        }
        // Players are stored separately from non-player entities in World.
        // Vanilla's roar affects them too, so query and apply the same AOE.
        for player in world.get_nearby_players(pos, ROAR_RADIUS) {
            let target_entity = &player.living_entity.entity;
            let target_pos = target_entity.pos.load();
            let dx = target_pos.x - pos.x;
            let dz = target_pos.z - pos.z;
            let denominator = (dx * dx + dz * dz).max(0.1);
            target_entity.apply_knockback(
                ROAR_KNOCKBACK,
                dx / denominator,
                dz / denominator,
                Some(entity),
            );
            player.damage_with_context(
                &*player as &dyn crate::entity::EntityBase,
                ROAR_DAMAGE,
                rocketmc_data::damage::DamageType::MOB_ATTACK,
                None,
                Some(entity as &dyn crate::entity::EntityBase),
                Some(entity as &dyn crate::entity::EntityBase),
            );
        }
    }

    fn stop(&mut self, _mob: &dyn Mob) {
        self.roar_ticks = 0;
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn can_stop(&self) -> bool {
        false
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK | Controls::JUMP
    }
}

pub struct RavagerEntity {
    pub mob_entity: MobEntity,
    pub raider_data: RaiderData,
    stun_ticks: AtomicI32,
}

impl RavagerEntity {
    #[must_use]
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let ravager = Self {
            mob_entity,
            raider_data: RaiderData::default(),
            stun_ticks: AtomicI32::new(0),
        };
        let mob_arc = Arc::new(ravager);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(
                1,
                Box::new(RavagerStunGoal {
                    ravager: Arc::downgrade(&mob_arc),
                }),
            );
            goal_selector.add_goal(
                2,
                Box::new(RoarGoal {
                    roar_ticks: 0,
                    roared: false,
                }),
            );
            goal_selector.add_goal(2, Box::new(HoldGroundAttackGoal::new(10.0)));
            goal_selector.add_goal(4, Box::new(MeleeAttackGoal::new(1.0, true)));
            goal_selector.add_goal(4, Box::new(LongDistancePatrolGoal::new(0.7, 0.595)));
            goal_selector.add_goal(4, Box::new(RaiderMoveThroughVillageGoal::new(1.05)));
            goal_selector.add_goal(4, Box::new(PathfindToRaidGoal::default()));
            goal_selector.add_goal(5, Box::new(RaiderCelebrationGoal));
            goal_selector.add_goal(5, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                6,
                LookAtEntityGoal::with_default(mob_weak, &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(7, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            target_selector.add_goal(2, raider::revenge_goal());
            hunting::apply(target_selector, &mob_arc.mob_entity, RAVAGER_HUNTS);
        };

        mob_arc
    }

    fn post_stun_roar(&self) {
        let entity = self.get_entity();
        let world = entity.world.load();
        let pos = entity.pos.load();
        world.play_sound_fine(
            Sound::EntityRavagerRoar,
            SoundCategory::Hostile,
            &pos,
            1.0,
            1.0,
        );
        if !entity.is_silent() {
            world.play_bedrock_level_sound("mob.ravager.roar", &pos, 0);
        }
        world.send_entity_status(entity, EntityStatus::RavagerRoared, ActorEventID::None);
        world.spawn_particle(
            pos,
            rocketmc_util::math::vector3::Vector3::new(0.5, 0.5, 0.5),
            0.02,
            12,
            Particle::Poof,
        );
        for (uuid, nearby) in world.get_nearby_entities(pos, ROAR_RADIUS) {
            if uuid == entity.entity_uuid || nearby.get_living_entity().is_none() {
                continue;
            }
            if nearby
                .get_entity()
                .entity_type
                .has_tag(&tag::EntityType::MINECRAFT_RAIDERS)
                || nearby.get_entity().entity_type == &EntityType::RAVAGER
            {
                continue;
            }
            let target_pos = nearby.get_entity().pos.load();
            let dx = target_pos.x - pos.x;
            let dz = target_pos.z - pos.z;
            let denominator = (dx * dx + dz * dz).max(0.1);
            nearby.get_entity().apply_knockback(
                ROAR_KNOCKBACK,
                dx / denominator,
                dz / denominator,
                Some(entity),
            );
            // `caller` is the victim; the ravager is both source and cause so
            // the death message reads "<victim> was slain by Ravager".
            nearby.damage_with_context(
                nearby.as_ref(),
                ROAR_DAMAGE,
                rocketmc_data::damage::DamageType::MOB_ATTACK,
                None,
                Some(entity as &dyn crate::entity::EntityBase),
                Some(entity as &dyn crate::entity::EntityBase),
            );
        }
        for player in world.get_nearby_players(pos, ROAR_RADIUS) {
            let target_entity = &player.living_entity.entity;
            let target_pos = target_entity.pos.load();
            let dx = target_pos.x - pos.x;
            let dz = target_pos.z - pos.z;
            let denominator = (dx * dx + dz * dz).max(0.1);
            target_entity.apply_knockback(
                ROAR_KNOCKBACK,
                dx / denominator,
                dz / denominator,
                Some(entity),
            );
            player.damage_with_context(
                &*player as &dyn crate::entity::EntityBase,
                ROAR_DAMAGE,
                rocketmc_data::damage::DamageType::MOB_ATTACK,
                None,
                Some(entity as &dyn crate::entity::EntityBase),
                Some(entity as &dyn crate::entity::EntityBase),
            );
        }
    }
}

struct RavagerStunGoal {
    ravager: Weak<RavagerEntity>,
}

impl Goal for RavagerStunGoal {
    fn can_start(&mut self, _mob: &dyn Mob) -> bool {
        self.ravager
            .upgrade()
            .is_some_and(|ravager| ravager.stun_ticks.load(Ordering::Relaxed) > 0)
    }

    fn should_continue(&mut self, _mob: &dyn Mob) -> bool {
        self.can_start(_mob)
    }

    fn start(&mut self, mob: &dyn Mob) {
        mob.get_mob_entity().steered().navigator().stop();
    }

    fn tick(&mut self, mob: &dyn Mob) {
        let Some(ravager) = self.ravager.upgrade() else {
            return;
        };
        mob.get_mob_entity().steered().navigator().stop();
        let current = ravager.stun_ticks.load(Ordering::Relaxed);
        let (next, _) = next_stun_tick(current);
        ravager.stun_ticks.store(next, Ordering::Relaxed);
    }

    fn stop(&mut self, _mob: &dyn Mob) {
        if let Some(ravager) = self.ravager.upgrade()
            && ravager.stun_ticks.load(Ordering::Relaxed) == 0
        {
            ravager.post_stun_roar();
        }
    }

    fn should_run_every_tick(&self) -> bool {
        true
    }

    fn controls(&self) -> Controls {
        Controls::MOVE | Controls::LOOK | Controls::JUMP
    }
}

impl CustomSound for RavagerEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        Some(Sound::EntityRavagerHurt)
    }

    fn death_sound(&self) -> Option<Sound> {
        Some(Sound::EntityRavagerDeath)
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some("mob.ravager.death")
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some("mob.ravager.hurt")
    }
}

impl Mob for RavagerEntity {
    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn on_attack_blocked_by_shield(&self) {
        if self.stun_ticks.load(Ordering::Relaxed) > 0 || self.get_random().random_range(0..2) != 0
        {
            return;
        }
        self.stun_ticks.store(STUN_DURATION, Ordering::Relaxed);
        let entity = self.get_entity();
        let pos = entity.pos.load();
        let world = entity.world.load();
        world.send_entity_status(entity, EntityStatus::RavagerStunned, ActorEventID::None);
        world.play_sound_fine(
            Sound::EntityRavagerStunned,
            SoundCategory::Hostile,
            &pos,
            1.0,
            1.0,
        );
        if !entity.is_silent() {
            world.play_bedrock_level_sound("mob.ravager.stun", &pos, 0);
        }
    }

    /// Vanilla `Ravager.doHurtTarget`: swing animation (event 4) and `attack` sound on every
    /// attack attempt.
    fn do_hurt_target(&self, target: &dyn EntityBase) -> bool {
        let entity = self.get_entity();
        entity.world.load().send_entity_status(
            entity,
            EntityStatus::StartAttacking,
            ActorEventID::StartAttacking,
        );
        self.play_entity_sound(Sound::EntityRavagerAttack, 1.0, 1.0);
        self.get_mob_entity().try_attack(entity, target)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        self.play_entity_sound(Sound::EntityRavagerStep, 0.15, 1.0);
        let entity = self.get_entity();
        if !entity.is_silent() {
            entity
                .world
                .load()
                .play_bedrock_level_sound("mob.ravager.step", &entity.pos.load(), 0);
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    /// The shield-stun roar can affect nearby players even when no player is
    /// the ravager's current target. Keep that AOE inside the conservative
    /// entity-island player bound without declaring the whole tick audited.
    fn player_tick_range(&self) -> f64 {
        ROAR_RADIUS
    }

    /// Include the displacement imparted by the post-stun roar in the
    /// conservative island bound.
    fn additional_tick_movement(&self) -> f64 {
        ROAR_KNOCKBACK
    }

    fn mob_tick(&self, _caller: &dyn EntityBase) {
        // Vanilla `Ravager.aiStep`: tramples crops and leaves it stands in,
        // every 5 ticks, when mobGriefing allows.
        let entity = &self.mob_entity.living_entity.entity;
        if entity.is_removed() {
            return;
        }
        if entity.tick_count.load(std::sync::atomic::Ordering::Relaxed) % TRAMPLE_INTERVAL != 0 {
            return;
        }
        let world = entity.world.load();
        if !world.level_info.load().game_rules.mob_griefing {
            return;
        }
        let bbox = entity.bounding_box.load();
        let min = bbox.min_block_pos();
        let max = bbox.max_block_pos();
        for block_pos in BlockPos::iterate(min, max) {
            let block = world.get_block(&block_pos);
            let is_trampleable = block.has_tag(&tag::Block::MINECRAFT_CROPS)
                || block.has_tag(&tag::Block::MINECRAFT_LEAVES);
            if is_trampleable {
                world.set_block_state(
                    &block_pos,
                    Block::AIR.default_state.id,
                    BlockFlags::NOTIFY_ALL,
                );
            }
        }
    }

    fn get_attack_bounding_box(
        &self,
        horizontal_expansion: f64,
    ) -> rocketmc_util::math::boundingbox::BoundingBox {
        // Vanilla `Ravager.getAttackBoundingBox`
        super::attack_bounding_box(&self.mob_entity.living_entity.entity, horizontal_expansion)
            .expand(-0.05, 0.0, -0.05)
    }

    fn as_patrolling_monster(&self) -> Option<&dyn PatrollingMonster> {
        Some(self)
    }

    fn as_raider(&self) -> Option<&dyn Raider> {
        Some(self)
    }

    fn mob_write_nbt(&self, nbt: &mut NbtCompound) {
        self.write_raider_nbt(nbt);
    }

    fn mob_read_nbt(&self, nbt: &NbtCompound) {
        self.read_raider_nbt(nbt);
    }
}

impl PatrollingMonster for RavagerEntity {
    fn get_patrol_data(&self) -> &PatrolData {
        &self.raider_data.patrol_data
    }

    fn can_be_leader(&self) -> bool {
        false
    }
}

impl Raider for RavagerEntity {
    fn get_raider_data(&self) -> &RaiderData {
        &self.raider_data
    }

    fn get_celebrate_sound(&self) -> Sound {
        Sound::EntityRavagerCelebrate
    }
}

#[cfg(test)]
mod tests {
    use super::{STUN_DURATION, next_stun_tick, roar_should_continue};

    #[test]
    fn ravager_shield_stun_lasts_forty_ticks() {
        assert_eq!(STUN_DURATION, 40);
        let mut remaining = STUN_DURATION;
        for _ in 0..STUN_DURATION - 1 {
            let (next, finished) = next_stun_tick(remaining);
            assert!(!finished);
            remaining = next;
        }
        let (next, finished) = next_stun_tick(remaining);
        assert_eq!(next, 0);
        assert!(finished);
    }

    #[test]
    fn ravager_stun_countdown_is_idempotent_at_zero() {
        assert_eq!(next_stun_tick(0), (0, false));
    }

    #[test]
    fn ravager_roar_goal_runs_for_its_full_forty_tick_window() {
        assert!(roar_should_continue(STUN_DURATION));
        assert!(roar_should_continue(1));
        assert!(!roar_should_continue(0));
    }
}
