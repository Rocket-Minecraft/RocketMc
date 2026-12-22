use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use rocketmc_data::BlockState;
use rocketmc_data::damage::DamageType;
use rocketmc_data::effect::StatusEffect;
use rocketmc_data::entity::EntityType;
use rocketmc_data::potion::Effect;
use rocketmc_data::sound::Sound;
use rocketmc_protocol::bedrock::server::actor_event::ActorEventID;
use rocketmc_protocol::bedrock::server::actor_event::SActorEvent;
use rocketmc_protocol::codec::var_int::VarInt;
use rocketmc_protocol::codec::var_ulong::VarULong;
use rocketmc_protocol::java::client::play::{CGameEvent, GameEvent};
use rocketmc_util::math::position::BlockPos;

use crate::entity::ai::behavior::hunting;
use crate::entity::mob::guardian::{
    ELDER_GUARDIAN_CHARGE_TICKS, GUARDIAN_HUNTS, GuardianAttackGoal,
};
use crate::entity::{
    Entity, EntityBase,
    ai::goal::{
        look_around::RandomLookAroundGoal, look_at_entity::LookAtEntityGoal, swim::SwimGoal,
        wander_around::WanderAroundGoal,
    },
    custom_sound::CustomSound,
    mob::{Mob, MobEntity},
};

const EFFECT_INTERVAL: i32 = 1200;

const fn elder_guardian_ambient_sound(in_water: bool) -> Sound {
    if in_water {
        Sound::EntityElderGuardianAmbient
    } else {
        Sound::EntityElderGuardianAmbientLand
    }
}

const fn elder_guardian_hurt_sound(in_water: bool) -> Sound {
    if in_water {
        Sound::EntityElderGuardianHurt
    } else {
        Sound::EntityElderGuardianHurtLand
    }
}

const fn elder_guardian_death_sound(in_water: bool) -> Sound {
    if in_water {
        Sound::EntityElderGuardianDeath
    } else {
        Sound::EntityElderGuardianDeathLand
    }
}

const fn elder_guardian_bedrock_hurt_sound(in_water: bool) -> &'static str {
    if in_water {
        "mob.elderguardian.hit"
    } else {
        "mob.guardian.land_hit"
    }
}

const fn elder_guardian_bedrock_death_sound(in_water: bool) -> &'static str {
    if in_water {
        "mob.elderguardian.death"
    } else {
        "mob.guardian.land_death"
    }
}

pub struct ElderGuardianEntity {
    pub mob_entity: MobEntity,
}

impl ElderGuardianEntity {
    pub fn new(entity: Entity) -> Arc<Self> {
        let mob_entity = MobEntity::new(entity);
        let guardian = Self { mob_entity };
        let mob_arc = Arc::new(guardian);
        let mob_weak: Weak<dyn Mob> = {
            let mob_arc: Arc<dyn Mob> = mob_arc.clone();
            Arc::downgrade(&mob_arc)
        };

        {
            let goal_selector = &mob_arc.mob_entity.goals_selector;

            goal_selector.add_goal(0, Box::new(SwimGoal::default()));
            goal_selector.add_goal(
                2,
                Box::new(GuardianAttackGoal::new(
                    ELDER_GUARDIAN_CHARGE_TICKS,
                    14.0,
                    (10.0, 12.0, 16.0),
                )),
            );
            goal_selector.add_goal(4, Box::new(WanderAroundGoal::new(1.0)));
            goal_selector.add_goal(
                5,
                LookAtEntityGoal::with_default(mob_weak.clone(), &EntityType::PLAYER, 8.0),
            );
            goal_selector.add_goal(6, Box::new(RandomLookAroundGoal::default()));

            let target_selector = &mob_arc.mob_entity.target_selector;
            hunting::apply(target_selector, &mob_arc.mob_entity, GUARDIAN_HUNTS);
        };

        mob_arc
    }
}

impl CustomSound for ElderGuardianEntity {
    fn hurt_sound(&self) -> Option<Sound> {
        Some(elder_guardian_hurt_sound(
            self.get_entity().touching_water.load(Ordering::Relaxed),
        ))
    }

    fn death_sound(&self) -> Option<Sound> {
        Some(elder_guardian_death_sound(
            self.get_entity().touching_water.load(Ordering::Relaxed),
        ))
    }

    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        Some(elder_guardian_bedrock_hurt_sound(
            self.get_entity().touching_water.load(Ordering::Relaxed),
        ))
    }

    fn bedrock_death_sound(&self) -> Option<&'static str> {
        Some(elder_guardian_bedrock_death_sound(
            self.get_entity().touching_water.load(Ordering::Relaxed),
        ))
    }
}

impl Mob for ElderGuardianEntity {
    fn as_custom_sound(&self) -> Option<&dyn CustomSound> {
        Some(self)
    }

    fn get_ambient_sound(&self) -> Option<Sound> {
        Some(elder_guardian_ambient_sound(
            self.get_entity().touching_water.load(Ordering::Relaxed),
        ))
    }

    fn play_ambient_sound(&self) {
        let entity = self.get_entity();
        let in_water = entity.touching_water.load(Ordering::Relaxed);
        self.make_sound(elder_guardian_ambient_sound(in_water));
        if !entity.is_silent() {
            entity.world.load().play_bedrock_level_sound(
                if in_water {
                    "mob.elderguardian.idle"
                } else {
                    "mob.guardian.land_idle"
                },
                &entity.pos.load(),
                0,
            );
        }
    }

    fn mob_get_swim_sound(&self) -> Option<Sound> {
        self.get_entity()
            .touching_water
            .load(Ordering::Relaxed)
            .then_some(Sound::EntityHostileSwim)
    }

    fn mob_play_step_sound(&self, _pos: &BlockPos, _state: &BlockState) {
        let entity = self.get_entity();
        if !entity.touching_water.load(Ordering::Relaxed) && !entity.is_silent() {
            self.play_entity_sound(Sound::EntityElderGuardianFlop, 1.0, 1.0);
            entity.world.load().play_bedrock_level_sound(
                "mob.guardian.flop",
                &entity.pos.load(),
                0,
            );
        }
    }

    fn get_mob_entity(&self) -> &MobEntity {
        &self.mob_entity
    }

    // Elder Guardian's appearance/effect pulse scans players 50 blocks away.
    // It is not a fully audited tick, so retain the conservative island path.
    fn player_tick_range(&self) -> f64 {
        50.0
    }

    fn custom_server_ai_step(&self, _caller: &dyn EntityBase) {
        let entity = &self.mob_entity.living_entity.entity;
        if !entity.is_alive() {
            return;
        }

        if (entity.tick_count.load(Ordering::Relaxed) + entity.entity_id) % EFFECT_INTERVAL == 0 {
            let pos = entity.pos.load();
            let world = entity.world.load();
            let players = world.get_nearby_players(pos, 50.0);
            let packet = CGameEvent::new(GameEvent::PlayElderGuardianMobAppearance, 1.0);

            for player in players {
                // The elder-guardian apparition is a per-player client event.
                // Java clients read the game event; Bedrock clients render the
                // ghost from the dedicated GuardianMiningFatigue actor event
                // targeted at the affected player.
                let bedrock_packet = SActorEvent {
                    target_runtime_id: VarULong(player.entity_id() as u64),
                    event_id: ActorEventID::GuardianMiningFatigue,
                    data: VarInt(0),
                    fire_at_position: None,
                };
                player.try_enqueue_packet_editioned(&packet, &bedrock_packet);
                player.living_entity.add_effect(Effect {
                    effect_type: &StatusEffect::MINING_FATIGUE,
                    duration: 6000,
                    amplifier: 2,
                    ambient: false,
                    show_particles: true,
                    show_icon: true,
                    blend: false,
                });
            }
        }
    }

    fn on_damage(&self, _damage_type: DamageType, source: Option<&dyn EntityBase>) {
        if let Some(src) = source
            && let Some(living) = src.get_living_entity()
            && src.get_entity().entity_id != self.get_entity().entity_id
        {
            // The guardian is the source of the reflected thorns damage;
            // passing the attacker here would incorrectly attribute it to itself.
            let _ = living.damage_with_context(
                src,
                2.0,
                DamageType::THORNS,
                None,
                Some(self.get_entity() as &dyn EntityBase),
                Some(self.get_entity() as &dyn EntityBase),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        elder_guardian_ambient_sound, elder_guardian_bedrock_death_sound,
        elder_guardian_bedrock_hurt_sound, elder_guardian_death_sound, elder_guardian_hurt_sound,
    };
    use rocketmc_data::sound::Sound;

    #[test]
    fn elder_guardian_water_and_land_sounds_are_selected_consistently() {
        assert_eq!(
            elder_guardian_ambient_sound(true),
            Sound::EntityElderGuardianAmbient
        );
        assert_eq!(
            elder_guardian_ambient_sound(false),
            Sound::EntityElderGuardianAmbientLand
        );
        assert_eq!(
            elder_guardian_hurt_sound(true),
            Sound::EntityElderGuardianHurt
        );
        assert_eq!(
            elder_guardian_hurt_sound(false),
            Sound::EntityElderGuardianHurtLand
        );
        assert_eq!(
            elder_guardian_death_sound(true),
            Sound::EntityElderGuardianDeath
        );
        assert_eq!(
            elder_guardian_death_sound(false),
            Sound::EntityElderGuardianDeathLand
        );
        assert_eq!(
            elder_guardian_bedrock_hurt_sound(true),
            "mob.elderguardian.hit"
        );
        assert_eq!(
            elder_guardian_bedrock_hurt_sound(false),
            "mob.guardian.land_hit"
        );
        assert_eq!(
            elder_guardian_bedrock_death_sound(true),
            "mob.elderguardian.death"
        );
        assert_eq!(
            elder_guardian_bedrock_death_sound(false),
            "mob.guardian.land_death"
        );
    }
}
