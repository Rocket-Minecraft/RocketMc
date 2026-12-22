use crate::entity::effect::MobEffect;
use crate::entity::living::LivingEntity;

pub struct RaidOmenMobEffect;

impl MobEffect for RaidOmenMobEffect {
    fn should_apply_effect_tick(&self, duration: i32, _amplifier: u8) -> bool {
        duration == 1
    }

    fn apply_effect_tick(&self, living: &LivingEntity, amplifier: u8) {
        let world = living.entity.world.load();
        if !world.dimension.can_start_raid {
            return;
        }
        if let Some(entity) = world.get_entity_by_id(living.entity.entity_id)
            && let Some(player) = entity.get_player()
            && !player.is_spectator()
        {
            let raid_pos = player
                .get_raid_omen_position()
                .unwrap_or_else(|| living.entity.block_pos.load());
            let mut raids = world
                .raids
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let raid_id = raids.create_or_extend_raid(raid_pos, &world, i32::from(amplifier));
            // Vanilla `Raid.absorbRaidOmen` only counts the trigger when no
            // wave has spawned yet.
            let first_raid = raid_id.is_some_and(|id| {
                raids
                    .get(id)
                    .is_none_or(|raid| raid.get_groups_spawned() == 0)
            });
            drop(raids);
            if first_raid {
                player.increment_stat(
                    rocketmc_data::statistic::StatisticCategory::Custom,
                    rocketmc_data::statistic::CustomStatistic::RaidTrigger as i32,
                    1,
                );
            }
            player.clear_raid_omen_position();
        }
    }
}
