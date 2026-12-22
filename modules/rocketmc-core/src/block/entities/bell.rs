use crate::block::entities::BlockEntity;
use crate::world::World;
use crossbeam::atomic::AtomicCell;
use rocketmc_data::block_properties::HorizontalFacing;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_data::tag::Taggable;
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_util::math::position::BlockPos;
use std::any::Any;
use std::sync::Arc;

pub struct BellBlockEntity {
    pub position: BlockPos,
    pub last_side_hit: AtomicCell<Option<HorizontalFacing>>,
    pub ring_ticks: AtomicCell<i32>,
    pub ringing: AtomicCell<bool>,
    resonating: AtomicCell<bool>,
    resonate_time: AtomicCell<i32>,
}

impl BellBlockEntity {
    pub const ID: &'static str = "minecraft:bell";
    #[must_use]
    pub const fn new(position: BlockPos) -> Self {
        Self {
            position,
            last_side_hit: AtomicCell::new(None),
            ring_ticks: AtomicCell::new(0),
            resonate_time: AtomicCell::new(0),
            resonating: AtomicCell::new(false),
            ringing: AtomicCell::new(false),
        }
    }
    pub fn activate(&self, direction: HorizontalFacing) {
        self.last_side_hit.store(Some(direction));
        // Vanilla `BellBlockEntity.triggerEvent` lets every new ring resonate again.
        self.resonate_time.store(0);
        if self.ringing.load() {
            self.ring_ticks.store(0);
        } else {
            self.ringing.store(true);
        }
    }
    /// Vanilla `BellBlockEntity.areRaidersNearby`: whether a raider is within 32 blocks.
    #[must_use]
    pub fn raiders_hear_bell(&self, world: &Arc<World>) -> bool {
        !self.raiders_in_range(world).is_empty()
    }

    /// Living raiders closer than 32 blocks to the bell.
    fn raiders_in_range(&self, world: &Arc<World>) -> Vec<Arc<dyn crate::entity::EntityBase>> {
        let center = self.position.to_centered_f64();
        let area = rocketmc_util::math::boundingbox::BoundingBox::from_block(&self.position)
            .expand(48.0, 48.0, 48.0);
        world
            .get_entities_at_box(&area)
            .into_iter()
            .filter(|candidate| {
                let entity = candidate.get_entity();
                candidate.get_living_entity().is_some()
                    && entity.is_alive()
                    && entity.pos.load().squared_distance_to_vec(&center) < 32.0 * 32.0
                    && entity
                        .entity_type
                        .has_tag(&rocketmc_data::tag::EntityType::MINECRAFT_RAIDERS)
            })
            .collect()
    }

    /// Vanilla `BellBlockEntity.makeRaidersGlow`: raiders in range glow for 3 seconds.
    fn make_raiders_glow(&self, world: &Arc<World>) {
        for raider in self.raiders_in_range(world) {
            if let Some(living) = raider.get_living_entity() {
                living.add_effect(rocketmc_data::potion::Effect {
                    effect_type: &rocketmc_data::effect::StatusEffect::GLOWING,
                    duration: 60,
                    amplifier: 0,
                    ambient: false,
                    show_particles: true,
                    show_icon: true,
                    blend: false,
                });
            }
        }
    }
}

impl BlockEntity for BellBlockEntity {
    fn write_nbt(&self, _nbt: &mut NbtCompound) {}

    fn from_nbt(_nbt: &NbtCompound, position: BlockPos) -> Self
    where
        Self: Sized,
    {
        Self::new(position)
    }

    fn tick(&self, world: &Arc<World>) {
        if self.ringing.load() {
            self.ring_ticks.fetch_add(1);
        }
        if self.ring_ticks.load() >= 50 {
            self.ringing.store(false);
            self.ring_ticks.store(0);
        }
        if self.ring_ticks.load() >= 5
            && self.resonate_time.load() == 0
            && !self.resonating.load()
            && self.raiders_hear_bell(world)
        {
            let mut cancelled = false;
            if let Some(server) = world.server.upgrade() {
                let mut event =
                    crate::plugin::api::events::block::bell_resonate::BellResonateEvent::new(
                        self.position,
                        world.clone(),
                    );
                server.plugin_manager.fire_blocking(&server, &mut event);
                cancelled = event.cancelled;
            }
            if cancelled {
                // Spent until the next ring, so the event is not repeated every tick.
                self.resonate_time.store(40);
            } else {
                self.resonating.store(true);
                world.play_sound_fine(
                    Sound::BlockBellResonate,
                    SoundCategory::Blocks,
                    &self.position.to_f64(),
                    1.0,
                    1.0,
                );
            }
        }

        if self.resonating.load() {
            if self.resonate_time.load() < 40 {
                self.resonate_time.fetch_add(1);
            } else {
                self.make_raiders_glow(world);
                self.resonating.store(false);
            }
        }
    }

    fn resource_location(&self) -> &'static str {
        Self::ID
    }

    fn get_position(&self) -> BlockPos {
        self.position
    }

    fn bedrock_block_actor_data(
        &self,
        _state_id: rocketmc_data::BlockStateId,
    ) -> Option<NbtCompound> {
        let direction = match self.last_side_hit.load() {
            Some(HorizontalFacing::South) => 0,
            Some(HorizontalFacing::West) => 1,
            Some(HorizontalFacing::North) => 2,
            Some(HorizontalFacing::East) => 3,
            None => 255,
        };
        Some(
            super::bedrock::BedrockBlockActorBuilder::new("Bell", self.position)
                .movable(false)
                .put_bool("Ringing", self.ringing.load())
                .put_int("Ticks", self.ring_ticks.load())
                .put_int("Direction", direction)
                .finish(),
        )
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
