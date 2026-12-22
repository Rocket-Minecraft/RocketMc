use super::{EnderDragonPhase, Phase};
use crate::entity::boss::ender_dragon::EnderDragonEntity;
use crate::entity::{Entity, area_effect_cloud::AreaEffectCloudEntity};
use rocketmc_data::entity::EntityType;
use rocketmc_util::math::vector3::Vector3;

/// Vanilla `SittingFlamingPhase`: the perched dragon breathes. After 10 ticks
/// it leaves a single 5-block dragon-breath cloud in front of its head that
/// lasts for the rest of the 10 second attack. After four attacks since it
/// landed it takes off, otherwise it scans for a player again.
pub struct SittingFlamingPhase;

impl Phase for SittingFlamingPhase {
    fn get_type(&self) -> EnderDragonPhase {
        EnderDragonPhase::SittingFlaming
    }

    fn is_sitting_or_hovering(&self) -> bool {
        true
    }

    fn begin(&self, dragon: &EnderDragonEntity) {
        let mut state = dragon.phase_state();
        state.ticks = 0;
        state.flame_attacks += 1;
        state.path_target = None;
    }

    fn end(&self, dragon: &EnderDragonEntity) {
        let cloud = dragon.phase_state().breath_cloud.take();
        if let Some(id) = cloud {
            let world = dragon.mob_entity.living_entity.entity.world.load();
            if let Some(cloud) = world.get_entity_by_id(id) {
                cloud.get_entity().remove();
            }
        }
    }

    fn server_tick(&self, dragon: &EnderDragonEntity) {
        let (ticks, attacks) = {
            let mut state = dragon.phase_state();
            state.ticks += 1;
            (state.ticks, state.flame_attacks)
        };
        if ticks >= 200 {
            if attacks >= 4 {
                dragon.set_phase(EnderDragonPhase::Takeoff);
            } else {
                dragon.set_phase(EnderDragonPhase::SittingScanning);
            }
        } else if ticks == 10 {
            spawn_breath_cloud(dragon);
        }
    }
}

#[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
fn spawn_breath_cloud(dragon: &EnderDragonEntity) {
    let living = &dragon.mob_entity.living_entity;
    let world = living.entity.world.load();
    let pos = dragon.pos();
    let head = dragon.head_pos();

    let dx = head.x - pos.x;
    let dz = head.z - pos.z;
    let len = dx.hypot(dz);
    let (nx, nz) = if len > 1e-5 {
        (dx / len, dz / len)
    } else {
        (0.0, 0.0)
    };
    let x = head.x + nx * 5.0 / 2.0;
    let z = head.z + nz * 5.0 / 2.0;
    let body_y = dragon.head_body_y();

    // Drop the cloud down to the floor in front of the head.
    let mut y = body_y;
    let mut found = false;
    while y >= f64::from(world.min_y) {
        let block = world.get_block_state(&rocketmc_util::math::position::BlockPos::new(
            x.floor() as i32,
            y.floor() as i32,
            z.floor() as i32,
        ));
        if !block.is_air() {
            found = true;
            break;
        }
        y -= 1.0;
        if y < 0.0 {
            break;
        }
    }
    let cloud_y = if found {
        y.floor() + 1.0
    } else {
        body_y.floor() + 1.0
    };

    let cloud_entity = Entity::new(
        world.clone(),
        Vector3::new(x, cloud_y, z),
        &EntityType::AREA_EFFECT_CLOUD,
    );
    let id = cloud_entity.entity_id;
    let cloud = AreaEffectCloudEntity::create_with_owner(
        cloud_entity,
        rocketmc_data::item_stack::ItemStack::new(0, &rocketmc_data::item::Item::DRAGON_BREATH),
        vec![(
            &rocketmc_data::effect::StatusEffect::INSTANT_DAMAGE,
            1,
            0,
            false,
            true,
            true,
        )],
        200, // duration
        5.0, // radius
        20,  // reapplication delay
        20,  // wait time
        0.0, // radius on use
        0,
        Some(living.entity.entity_uuid),
    );
    world.spawn_entity(cloud);
    dragon.phase_state().breath_cloud = Some(id);
}
