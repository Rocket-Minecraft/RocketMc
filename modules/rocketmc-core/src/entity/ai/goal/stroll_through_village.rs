use rocketmc_util::math::vector3::Vector3;
use rocketmc_world::poi::SectionPos;

use super::wander_around::WanderAroundGoal;
use crate::entity::ai::util::land_random_pos;
use crate::entity::mob::Mob;

/// Vanilla `StrollThroughVillageGoal`: how many sections away a village may
/// still be for the goal to pick a position (`isCloseToVillage(pos, 6)`).
const VILLAGE_SECTION_DISTANCE: i32 = 6;
const HORIZONTAL_RANGE: i32 = 15;
const VERTICAL_RANGE: i32 = 7;

/// Vanilla `StrollThroughVillageGoal`: at night, a mob close to a village
/// strolls towards its sections.
#[must_use]
pub const fn stroll_through_village(speed: f64, interval: i32) -> WanderAroundGoal {
    WanderAroundGoal::with_interval(speed, interval)
        .with_check_no_action_time(false)
        .with_start_condition(can_stroll)
        .with_position(village_position, 0.0)
}

fn can_stroll(mob: &dyn Mob) -> bool {
    let world = mob.get_entity().world.load();
    // Vanilla only strolls through villages while it is dark outside.
    !world.is_bright_outside()
        && world.is_close_to_village(&mob.get_entity().block_pos.load(), VILLAGE_SECTION_DISTANCE)
}

fn village_position(mob: &dyn Mob) -> Option<Vector3<f64>> {
    let world = mob.get_entity().world.load_full();
    // Vanilla scores candidates by their section's village distance,
    // `LandRandomPos.getPos(mob, 15, 7, pos -> -sectionsToVillage(...))`.
    land_random_pos::get_pos_weighted(mob, HORIZONTAL_RANGE, VERTICAL_RANGE, |pos| {
        -f64::from(world.sections_to_village(SectionPos::of(&pos)))
    })
}
