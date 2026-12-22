use crate::entity::mob::Mob;
use rocketmc_data::sound::{Sound, SoundCategory};

pub trait CustomSound: Mob {
    fn death_sound(&self) -> Option<Sound>;
    fn hurt_sound(&self) -> Option<Sound>;

    /// Bedrock's separate level-sound identifier for the death voice, when one exists.
    fn bedrock_death_sound(&self) -> Option<&'static str> {
        None
    }

    /// Bedrock's separate level-sound identifier for the hurt voice, when one exists.
    fn bedrock_hurt_sound(&self) -> Option<&'static str> {
        None
    }

    fn sound_volume(&self) -> f32 {
        1.0
    }

    fn sound_category(&self) -> SoundCategory {
        self.sound_source()
    }

    fn voice_pitch(&self) -> f32 {
        self.get_mob_entity().living_entity.get_pitch()
    }
}
