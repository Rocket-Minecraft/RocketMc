use rocketmc_data::tag::{Tag, Taggable};
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use std::sync::atomic::{AtomicI64, Ordering};

use super::{Controls, Goal, GoalReach};
use crate::entity::ai::util::default_random_pos;
use crate::entity::{ai::pathfinder::NavigatorGoal, mob::Mob};

/// Vanilla-style "run away from a repellent block" goal (Piglin/PiglinBrute
/// retreating from soul fire, Hoglin fleeing warped fungus). Scans a box for
/// blocks carrying a repellent tag, then navigates to the sampled position
/// farthest from the nearest repellent.
///
/// Vanilla `RunAwayGoal`: calm mobs only — a fighting mob keeps its target
/// and the generic fire pathfinding maluses still route paths around the
/// repellent while fighting.
pub struct RetreatFromBlockGoal {
    speed: f64,
    range_h: i32,
    range_v: i32,
    repellents: &'static Tag,
    flee_distance: f64,
    calm_only: bool,
    /// World age before which the goal may not start again.
    next_allowed_age: AtomicI64,
    target: Option<Vector3<f64>>,
}

impl RetreatFromBlockGoal {
    #[must_use]
    pub fn new(
        speed: f64,
        range_h: i32,
        range_v: i32,
        repellents: &'static Tag,
        flee_distance: f64,
    ) -> Box<Self> {
        Box::new(Self {
            speed,
            range_h,
            range_v,
            repellents,
            flee_distance,
            calm_only: true,
            next_allowed_age: AtomicI64::new(0),
            target: None,
        })
    }

    /// Like [`Self::new`], but the goal also runs while the mob has an attack target.
    ///
    /// Hoglins need this: they target any nearby player, so a calm-only goal never
    /// started and they ignored warped fungus, respawn anchors and portals.
    #[must_use]
    pub fn new_while_fighting(
        speed: f64,
        range_h: i32,
        range_v: i32,
        repellents: &'static Tag,
        flee_distance: f64,
    ) -> Box<Self> {
        Box::new(Self {
            speed,
            range_h,
            range_v,
            repellents,
            flee_distance,
            calm_only: false,
            next_allowed_age: AtomicI64::new(0),
            target: None,
        })
    }

    #[must_use]
    pub const fn allow_while_fighting(mut self) -> Self {
        self.calm_only = false;
        self
    }

    /// The nearest repellent block inside the scan box.
    fn find_repellent(&self, mob: &dyn Mob) -> Option<BlockPos> {
        let entity = mob.get_entity();
        let world = entity.world.load();
        let center = entity.block_pos.load();

        let mut best: Option<(i32, BlockPos)> = None;
        for dy in -self.range_v..=self.range_v {
            for dx in -self.range_h..=self.range_h {
                for dz in -self.range_h..=self.range_h {
                    let pos = BlockPos::new(center.0.x + dx, center.0.y + dy, center.0.z + dz);
                    if !world.get_block_and_state(&pos).0.has_tag(self.repellents) {
                        continue;
                    }
                    let distance = dx.abs() + dy.abs() + dz.abs();
                    if best
                        .as_ref()
                        .is_none_or(|&(best_distance, _)| distance < best_distance)
                    {
                        best = Some((distance, pos));
                    }
                }
            }
        }
        best.map(|(_, pos)| pos)
    }

    /// Samples random positions and keeps the one farthest from the repellent
    /// (vanilla `PanicGoal.findRandomPosition` semantics).
    fn find_flee_position(&self, mob: &dyn Mob, away_from: &BlockPos) -> Option<Vector3<f64>> {
        let away_from = away_from.to_f64();
        let mut best: Option<(f64, Vector3<f64>)> = None;
        for _ in 0..8 {
            let Some(candidate) = default_random_pos::get_pos(mob, self.range_h, self.range_v)
            else {
                continue;
            };
            let away = candidate.squared_distance_to_vec(&away_from);
            if best
                .as_ref()
                .is_none_or(|&(best_distance, _)| away > best_distance)
            {
                best = Some((away, candidate));
            }
        }
        best.map(|(_, pos)| pos)
    }

    /// Whether the mob is still inside the flee radius of `away_from`.
    fn still_too_close(&self, mob: &dyn Mob, away_from: &BlockPos) -> bool {
        let center = mob.get_entity().block_pos.load().to_f64();
        let away = center.squared_distance_to_vec(&away_from.to_f64());
        away < self.flee_distance * self.flee_distance
    }
}

impl Goal for RetreatFromBlockGoal {
    fn tick_reach(&self, _mob: &dyn Mob, running: bool) -> Option<GoalReach> {
        running.then(|| GoalReach {
            speed: self.speed,
            ..GoalReach::default()
        })
    }

    fn can_start(&mut self, mob: &dyn Mob) -> bool {
        if self.calm_only && mob.get_mob_entity().get_target().is_some() {
            return false;
        }
        let age = mob.get_entity().world.load().get_world_age();
        if age < self.next_allowed_age.load(Ordering::Relaxed) {
            return false;
        }
        let Some(repellent) = self.find_repellent(mob) else {
            return false;
        };
        self.target = self.find_flee_position(mob, &repellent);
        self.target.is_some()
    }

    fn should_continue(&mut self, mob: &dyn Mob) -> bool {
        !mob.is_navigator_idle()
            && self.find_repellent(mob).is_some_and(|repellent| {
                // Keep running until the mob has actually left the flee radius
                // (vanilla `RunAwayGoal` keeps the avoid walk target until the
                // repellent is out of range).
                self.still_too_close(mob, &repellent)
            })
    }

    fn start(&mut self, mob: &dyn Mob) {
        if let Some(target) = self.target.take() {
            let pos = mob.get_mob_entity().living_entity.entity.pos.load();
            mob.get_mob_entity()
                .steered()
                .navigator()
                .set_progress(NavigatorGoal::new(pos, target, self.speed));
        }
    }

    fn stop(&mut self, mob: &dyn Mob) {
        self.target = None;
        // Re-check (and flee again) at most twice a second.
        self.next_allowed_age.store(
            mob.get_entity().world.load().get_world_age() + 10,
            Ordering::Relaxed,
        );
    }

    fn controls(&self) -> Controls {
        Controls::MOVE
    }
}
