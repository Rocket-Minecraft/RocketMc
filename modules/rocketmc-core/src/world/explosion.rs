use std::sync::Arc;

use rand::RngExt;
use rocketmc_data::{
    Block, BlockState, BlockStateId, damage::DamageType, entity::EntityType, fluid::Fluid,
    particle::Particle, sound::Sound,
};
use rocketmc_util::math::{boundingbox::BoundingBox, position::BlockPos, vector3::Vector3};
use rocketmc_world::chunk::ChunkData;
use rustc_hash::FxHashMap;
use tracing::trace_span;

use crate::{
    block::{
        ExplodeArgs,
        blocks::fire::{FireBlockBase, fire::FireBlock},
        drop_loot,
    },
    entity::{Entity, EntityBase},
    world::loot::LootContextParameters,
};

use super::{BlockFlags, World};

/// Tracks which quantized explosion positions already ran terrain raycasting
/// this tick with a zero-block result, so subsequent identical-coordinate TNTs
/// in the same cluster can skip the full 1352-ray sweep (deduplication option
/// (a) exact, with the zero-block short-circuit from the spec).
///
/// The key is `(x, y, z, power_bits)`: the block position plus the explosion power.
/// The map stores `true` when the first explosion at that position destroyed
/// *at least one* block (i.e. the terrain changed and the next explosion must
/// re-run), and `false` when it destroyed zero blocks (terrain unchanged,
/// skip safe).
pub type ExplosionDeduplicationCache = FxHashMap<(i32, i32, i32, u32), bool>;

/// One position of the per-explosion block cache (vanilla `ServerExplosion.CachedBlock`).
#[derive(Clone, Copy)]
struct CachedExplosionBlock {
    block: &'static Block,
    state: &'static BlockState,
    /// Air without a fluid: no resistance, never destroyed.
    empty: bool,
    protects_rail: bool,
    resistance: Option<f32>,
}

/// Defines the type of explosion interaction with the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplosionInteraction {
    None,
    Block,
    Mob,
    Tnt,
    Trigger,
}

/// Defines how an explosion interacts with blocks in the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockInteraction {
    /// Keeps blocks intact (no block damage, no drops).
    Keep,
    /// Destroys blocks and drops 100% of items without decay.
    Destroy,
    /// Destroys blocks and applies loot decay based on explosion radius.
    DestroyWithDecay,
    /// Triggers block effects without destroying them.
    TriggerBlock,
}

/// Defines how damage and block destruction are calculated for an explosion.
pub trait ExplosionDamageCalculator: Send + Sync {
    /// Returns the block's explosion resistance. If None, the block is treated as air/empty.
    fn get_block_explosion_resistance(
        &self,
        _explosion: &Explosion,
        _world: &World,
        _pos: &BlockPos,
        block: &Block,
        fluid: &rocketmc_data::fluid::FluidState,
    ) -> Option<f32> {
        if block.default_state.is_air() && fluid.is_empty {
            None
        } else {
            Some(fluid.blast_resistance.max(block.blast_resistance))
        }
    }

    /// Returns whether this block should be destroyed / affected by the explosion.
    fn should_block_explode(
        &self,
        _explosion: &Explosion,
        _world: &World,
        _pos: &BlockPos,
        _block: &Block,
        _power: f32,
    ) -> bool {
        true
    }

    /// Returns whether the entity should take damage from the explosion.
    fn should_damage_entity(&self, _explosion: &Explosion, _entity: &dyn EntityBase) -> bool {
        true
    }

    /// Returns knockback multiplier for the given entity (default 1.0).
    fn get_knockback_multiplier(&self, _entity: &dyn EntityBase) -> f32 {
        1.0
    }

    /// Calculates the damage amount to deal to the entity given the exposure.
    fn get_entity_damage_amount(
        &self,
        explosion: &Explosion,
        entity: &dyn EntityBase,
        exposure: f32,
    ) -> f32 {
        let radius = explosion.power as f64 * 2.0;
        let distance = (entity
            .get_entity()
            .pos
            .load()
            .squared_distance_to_vec(&explosion.pos))
        .sqrt()
            / radius;
        let damage_multiplier = (1.0 - distance) * exposure as f64;
        // Vanilla `ExplosionDamageCalculator.getEntityDamageAmount`: the scale is
        // `7 * f` with `f = radius * 2` (the same value the distance is divided by),
        // not `7 * radius`. Using the plain power halved every explosion's damage
        // (end crystal point-blank 85 instead of 43, creeper 43 instead of 22).
        (f64::midpoint(damage_multiplier * damage_multiplier, damage_multiplier) * 7.0 * radius
            + 1.0) as f32
    }
}

/// Default explosion damage calculator implementing vanilla standard explosion rules.
pub struct DefaultExplosionDamageCalculator;

impl ExplosionDamageCalculator for DefaultExplosionDamageCalculator {}

/// Vanilla `PrimedTnt.USED_PORTAL_DAMAGE_CALCULATOR`: a TNT that came through
/// a portal cannot destroy portal blocks with its explosion.
pub struct UsedPortalDamageCalculator;

impl ExplosionDamageCalculator for UsedPortalDamageCalculator {
    fn get_block_explosion_resistance(
        &self,
        explosion: &Explosion,
        world: &World,
        pos: &BlockPos,
        block: &Block,
        fluid: &rocketmc_data::fluid::FluidState,
    ) -> Option<f32> {
        // Vanilla treats the nether portal like air, so the blast reaches
        // through it.
        if block == &Block::NETHER_PORTAL {
            return None;
        }
        DefaultExplosionDamageCalculator
            .get_block_explosion_resistance(explosion, world, pos, block, fluid)
    }

    fn should_block_explode(
        &self,
        explosion: &Explosion,
        world: &World,
        pos: &BlockPos,
        block: &Block,
        power: f32,
    ) -> bool {
        block != &Block::NETHER_PORTAL
            && DefaultExplosionDamageCalculator
                .should_block_explode(explosion, world, pos, block, power)
    }
}

/// A configurable explosion damage calculator (e.g. for wind charges, mace wind bursts).
pub struct SimpleExplosionDamageCalculator {
    pub damages_entities: bool,
    pub knockback_multiplier: Option<f32>,
    /// Registry IDs of the blocks immune to this explosion (members of a block
    /// tag such as `#minecraft:blocks_wind_charge_explosions`).
    pub immune_blocks: Option<&'static [u16]>,
}

impl SimpleExplosionDamageCalculator {
    #[must_use]
    pub const fn new(
        damages_entities: bool,
        knockback_multiplier: Option<f32>,
        immune_blocks: Option<&'static [u16]>,
    ) -> Self {
        Self {
            damages_entities,
            knockback_multiplier,
            immune_blocks,
        }
    }
}

impl ExplosionDamageCalculator for SimpleExplosionDamageCalculator {
    fn get_block_explosion_resistance(
        &self,
        _explosion: &Explosion,
        _world: &World,
        _pos: &BlockPos,
        block: &Block,
        fluid: &rocketmc_data::fluid::FluidState,
    ) -> Option<f32> {
        if let Some(immune_ids) = self.immune_blocks
            && immune_ids.contains(&block.id.as_u16())
        {
            return None;
        }
        if block.default_state.is_air() && fluid.is_empty {
            None
        } else {
            Some(fluid.blast_resistance.max(block.blast_resistance))
        }
    }

    fn should_block_explode(
        &self,
        _explosion: &Explosion,
        _world: &World,
        _pos: &BlockPos,
        block: &Block,
        _power: f32,
    ) -> bool {
        // Wind-charge-style bursts cannot DESTROY blocks, but the TRIGGER
        // interaction still needs the positions the burst reaches: vanilla
        // collects them and calls `onExplosionHit` (priming TNT, pressing
        // buttons and levers). Whether a position is destroyed or only
        // triggered is decided by the explosion's block interaction, not by
        // the calculator — so every non-immune block is reported.
        if let Some(immune_ids) = self.immune_blocks
            && immune_ids.contains(&block.id.as_u16())
        {
            return false;
        }
        true
    }

    fn should_damage_entity(&self, _explosion: &Explosion, _entity: &dyn EntityBase) -> bool {
        self.damages_entities
    }

    fn get_knockback_multiplier(&self, _entity: &dyn EntityBase) -> f32 {
        self.knockback_multiplier.unwrap_or(1.0)
    }
}

pub struct Explosion {
    power: f32,
    pos: Vector3<f64>,
    block_interaction: BlockInteraction,
    damage_calculator: Option<Arc<dyn ExplosionDamageCalculator>>,
    preserve_rails: bool,
    /// Whether the explosion sets surviving positions on fire, vanilla's `fire` flag.
    fire: bool,
    /// Vanilla damage source's causing entity (the igniter), for kill credit.
    cause: Option<Arc<dyn EntityBase>>,
    /// Replaces the default explosion damage type (e.g. `bad_respawn_point`).
    damage_type_override: Option<DamageType>,
    /// The entity type that caused it (such as a wind charge), for `fall_after_explosion`.
    source_type: Option<&'static EntityType>,
    /// Sound sent in the explosion packet. Vanilla `ServerExplosion` defaults to
    /// `entity.generic.explode` but wind-charge-style bursts use
    /// `entity.wind_charge.wind_burst` / `entity.breeze.wind_burst`.
    sound: Sound,
    /// Particle sent in the explosion packet for radii below 2.0
    /// (vanilla default: `explosion`, wind charges: `gust_emitter_small`).
    small_particle: Particle,
    /// Particle sent in the explosion packet for radii of 2.0 and above
    /// (vanilla default: `explosion_emitter`, wind charges: `gust_emitter_large`).
    large_particle: Particle,
}

impl Explosion {
    /// Records which kind of entity caused the explosion.
    #[must_use]
    pub const fn with_source_type(mut self, source_type: Option<&'static EntityType>) -> Self {
        self.source_type = source_type;
        self
    }

    /// Sets vanilla's `fire` flag: after destroying blocks, surviving positions
    /// may catch fire (`ServerExplosion.createFire`).
    #[must_use]
    pub const fn with_fire(mut self, fire: bool) -> Self {
        self.fire = fire;
        self
    }

    /// Credits the explosion's damage to `cause`.
    #[must_use]
    pub fn with_cause(mut self, cause: Option<Arc<dyn EntityBase>>) -> Self {
        self.cause = cause;
        self
    }

    #[must_use]
    pub const fn with_damage_type(mut self, damage_type: DamageType) -> Self {
        self.damage_type_override = Some(damage_type);
        self
    }

    #[must_use]
    pub const fn new(power: f32, pos: Vector3<f64>, block_interaction: BlockInteraction) -> Self {
        Self {
            power,
            pos,
            block_interaction,
            damage_calculator: None,
            preserve_rails: false,
            fire: false,
            cause: None,
            damage_type_override: None,
            source_type: None,
            sound: Sound::EntityGenericExplode,
            small_particle: Particle::Explosion,
            large_particle: Particle::ExplosionEmitter,
        }
    }

    /// Overrides the sound and particles sent in the explosion packet, mirroring
    /// vanilla `ServerLevel.explode(..., smallParticle, largeParticle, sound)`.
    #[must_use]
    pub const fn with_visuals(
        mut self,
        sound: Sound,
        small_particle: Particle,
        large_particle: Particle,
    ) -> Self {
        self.sound = sound;
        self.small_particle = small_particle;
        self.large_particle = large_particle;
        self
    }

    /// The sound event clients should play for this explosion.
    #[must_use]
    pub const fn sound(&self) -> Sound {
        self.sound
    }

    /// The particle clients should render: the small variant for radii below
    /// 2.0 and the large variant above, like vanilla `ServerExplosion`.
    #[must_use]
    pub const fn particle(&self) -> Particle {
        if self.power < 2.0 {
            self.small_particle
        } else {
            self.large_particle
        }
    }

    #[must_use]
    pub fn with_damage_calculator(
        mut self,
        calculator: Arc<dyn ExplosionDamageCalculator>,
    ) -> Self {
        self.damage_calculator = Some(calculator);
        self
    }

    #[must_use]
    pub const fn preserving_rails(mut self) -> Self {
        self.preserve_rails = true;
        self
    }

    fn protects_rail(&self, world: &World, pos: &BlockPos, block: &Block) -> bool {
        self.preserve_rails && (Self::is_rail(block) || Self::is_rail(world.get_block(&pos.up())))
    }

    fn is_rail(block: &Block) -> bool {
        block.id == Block::RAIL.id
            || block.id == Block::POWERED_RAIL.id
            || block.id == Block::DETECTOR_RAIL.id
            || block.id == Block::ACTIVATOR_RAIL.id
    }

    #[allow(clippy::too_many_lines)]
    fn get_blocks_to_destroy(
        &self,
        world: &World,
    ) -> FxHashMap<BlockPos, (&'static Block, &'static BlockState)> {
        let mut map = FxHashMap::default();

        let mut chunk_cache: FxHashMap<
            rocketmc_util::math::vector2::Vector2<i32>,
            Option<Arc<ChunkData>>,
        > = FxHashMap::default();

        let default_calc = DefaultExplosionDamageCalculator;
        let calc: &dyn ExplosionDamageCalculator = match &self.damage_calculator {
            Some(c) => c.as_ref(),
            None => &default_calc,
        };

        let mut block_cache: FxHashMap<BlockPos, CachedExplosionBlock> = FxHashMap::default();

        for x in 0..16 {
            for y in 0..16 {
                for z in 0..16 {
                    if x > 0 && x < 15 && y > 0 && y < 15 && z > 0 && z < 15 {
                        continue;
                    }

                    let mut dir_x = f64::from(x) / 7.5 - 1.0;
                    let mut dir_y = f64::from(y) / 7.5 - 1.0;
                    let mut dir_z = f64::from(z) / 7.5 - 1.0;

                    let length = (dir_x * dir_x + dir_y * dir_y + dir_z * dir_z).sqrt();
                    dir_x /= length;
                    dir_y /= length;
                    dir_z /= length;

                    let mut pos_x = self.pos.x;
                    let mut pos_y = self.pos.y;
                    let mut pos_z = self.pos.z;

                    let random_val = rand::random::<f32>();
                    let mut h = self.power * random_val.mul_add(0.6, 0.7);

                    while h > 0.0 {
                        let block_pos = BlockPos::floored(pos_x, pos_y, pos_z);

                        if !world.is_in_build_limit(block_pos) {
                            break;
                        }

                        let (chunk_pos, relative) = block_pos.chunk_and_chunk_relative_position();

                        // Vanilla `ServerExplosion.blockCache`: a block's state, fluid and
                        // blast resistance cannot change during the sweep, and the 1352 rays
                        // revisit the same few hundred positions thousands of times.
                        let cached = *block_cache.entry(block_pos).or_insert_with(|| {
                            let chunk_opt = chunk_cache.entry(chunk_pos).or_insert_with(|| {
                                world
                                    .level
                                    .read_chunk_sync(&chunk_pos, std::clone::Clone::clone)
                            });

                            let state_id = if let Some(chunk) = chunk_opt {
                                chunk
                                    .section
                                    .get_block_absolute_y(
                                        relative.x as usize,
                                        block_pos.0.y,
                                        relative.z as usize,
                                    )
                                    .unwrap_or(Block::AIR.default_state.id)
                            } else {
                                Block::AIR.default_state.id
                            };

                            let (block, state) = BlockState::from_id_with_block(state_id);

                            let (_fluid, fluid_state) = Fluid::from_state_id(state_id).map_or_else(
                                || {
                                    if block.is_waterlogged(state_id) {
                                        (&Fluid::FLOWING_WATER, &Fluid::FLOWING_WATER.states[0])
                                    } else {
                                        (&Fluid::EMPTY, &Fluid::EMPTY.states[0])
                                    }
                                },
                                |raw_fluid| {
                                    let f = raw_fluid.to_flowing();
                                    (f, &f.states[0])
                                },
                            );

                            let empty = state.is_air() && fluid_state.is_empty;
                            let protects_rail =
                                !empty && self.protects_rail(world, &block_pos, block);
                            let resistance = if empty {
                                None
                            } else if protects_rail {
                                Some(0.0)
                            } else {
                                calc.get_block_explosion_resistance(
                                    self,
                                    world,
                                    &block_pos,
                                    block,
                                    fluid_state,
                                )
                            };
                            CachedExplosionBlock {
                                block,
                                state,
                                empty,
                                protects_rail,
                                resistance,
                            }
                        });
                        let CachedExplosionBlock {
                            block,
                            state,
                            empty,
                            protects_rail,
                            resistance,
                        } = cached;

                        if empty {
                            // Vanilla `calculateExplodedPositions` also collects traversed
                            // air positions: they offer no resistance, but `createFire`
                            // can ignite them afterwards. Nothing else uses them (air is
                            // skipped when blocks are destroyed), and a big explosion
                            // crosses thousands of air blocks, so only fire explosions
                            // pay for collecting them.
                            if self.fire
                                && h > 0.0
                                && calc.should_block_explode(self, world, &block_pos, block, h)
                            {
                                map.insert(block_pos, (block, state));
                            }
                        } else {
                            if let Some(resistance) = resistance {
                                h -= (resistance + 0.3) * 0.3;
                            }

                            if h > 0.0
                                && !protects_rail
                                && calc.should_block_explode(self, world, &block_pos, block, h)
                            {
                                map.insert(block_pos, (block, state));
                            }
                        }

                        pos_x += dir_x * 0.3;
                        pos_y += dir_y * 0.3;
                        pos_z += dir_z * 0.3;
                        h -= 0.225_000_01;
                    }
                }
            }
        }
        map
    }

    fn damage_entities(&self, world: &Arc<World>) {
        // Explosion is too small
        if self.power < 1.0e-5 {
            return;
        }

        let radius = self.power as f64 * 2.0;
        let min_x = (self.pos.x - radius - 1.0).floor() as i32;
        let max_x = (self.pos.x + radius + 1.0).floor() as i32;
        let min_y = (self.pos.y - radius - 1.0).floor() as i32;
        let max_y = (self.pos.y + radius + 1.0).floor() as i32;
        let min_z = (self.pos.z - radius - 1.0).floor() as i32;
        let max_z = (self.pos.z + radius + 1.0).floor() as i32;

        let search_box = BoundingBox::new(
            Vector3::new(min_x as f64, min_y as f64, min_z as f64),
            Vector3::new(max_x as f64, max_y as f64, max_z as f64),
        );

        let entities = world.get_all_at_box(&search_box);

        let default_calc = DefaultExplosionDamageCalculator;
        let calc: &dyn ExplosionDamageCalculator = match &self.damage_calculator {
            Some(c) => c.as_ref(),
            None => &default_calc,
        };
        // Wither explosions use `player_explosion`'s vanilla message id even
        // though the causing entity is the Wither, not a player. Other mob
        // and environmental explosions retain the generic explosion damage type.
        let damage_type = self.damage_type_override.unwrap_or_else(|| {
            explosion_damage_type(
                self.cause
                    .as_ref()
                    .map(|cause| cause.get_entity().entity_type),
            )
        });

        // Entities sharing the exact same bounding box (stacked TNT in a cannon, piles of
        // items) see the same line of sight. Terrain is not touched until after this
        // loop, so reusing the first result is exact, not an approximation.
        let mut exposure_cache: FxHashMap<[u64; 6], f32> = FxHashMap::default();

        for entity_base in entities {
            if entity_base.is_immune_to_explosion() {
                continue;
            }

            // Skip spectators (no damage, no knockback)
            if entity_base.is_spectator() {
                continue;
            }

            let entity = entity_base.get_entity();

            let distance = (entity.pos.load().squared_distance_to_vec(&self.pos)).sqrt() / radius;
            if distance > 1.0 {
                continue;
            }

            let should_damage = calc.should_damage_entity(self, entity_base.as_ref());
            let knockback_multiplier = calc.get_knockback_multiplier(entity_base.as_ref()) as f64;

            let exposure = if !should_damage && knockback_multiplier == 0.0 {
                0.0
            } else {
                let bbox = entity.bounding_box.load();
                let key = [
                    bbox.min.x.to_bits(),
                    bbox.min.y.to_bits(),
                    bbox.min.z.to_bits(),
                    bbox.max.x.to_bits(),
                    bbox.max.y.to_bits(),
                    bbox.max.z.to_bits(),
                ];
                f64::from(
                    *exposure_cache
                        .entry(key)
                        .or_insert_with(|| Self::calculate_exposure(&self.pos, entity, world)),
                )
            };

            // No zero-exposure skip: vanilla `ServerExplosion.hurtEntities`
            // never filters on `getSeenPercent == 0`. An entity fully shielded
            // from the blast (a floor or wall between it and the centre — the
            // usual case whenever the victim is not on the explosion's block
            // level) still takes the formula's `+ 1.0` minimum damage and runs
            // the same knockback / explosion-hit flow; the distance itself is
            // always the true 3D distance from the centre.

            // Creative and spectator players cannot be hurt by an explosion (they still get
            // knocked back below, like vanilla).
            let immune_player = entity_base
                .get_player()
                .is_some_and(|player| player.is_creative() || entity_base.is_spectator());

            if should_damage && !immune_player {
                let damage =
                    calc.get_entity_damage_amount(self, entity_base.as_ref(), exposure as f32);
                if let Some(player) = entity_base.get_player() {
                    // Go through `Player::damage_with_context` so the player's own checks
                    // (abilities invulnerability, difficulty scaling, still loading in) run.
                    // Calling the inner `Entity` skipped them and went straight to the living
                    // entity, whose creative-cause rule (`is_invulnerable_to`) then lets the
                    // creative player who lit the TNT hurt, and kill, themselves.
                    player.damage_with_context(
                        entity_base.as_ref(),
                        damage,
                        damage_type,
                        Some(self.pos),
                        None,
                        self.cause.as_deref(),
                    );
                } else {
                    entity.damage_with_context(
                        entity_base.as_ref(),
                        damage,
                        damage_type,
                        Some(self.pos),
                        None,
                        self.cause.as_deref(),
                    );
                }
            }

            // Calculate and apply knockback
            let dir_pos = if entity.entity_type == &EntityType::TNT {
                entity.pos.load()
            } else {
                entity.get_eye_pos()
            };
            let direction = (dir_pos - self.pos).normalize();

            let mut knockback_power = (1.0 - distance) * exposure * knockback_multiplier;
            // Vanilla `ServerExplosion.hurtEntities`: living entities scale the
            // knockback by `1 - explosion_knockback_resistance`.
            if let Some(living) = entity_base.get_living_entity() {
                knockback_power *= 1.0
                    - living.get_attribute_value(
                        &rocketmc_data::attributes::Attributes::EXPLOSION_KNOCKBACK_RESISTANCE,
                    );
            }
            let knockback = direction * knockback_power;
            // Vanilla `ServerExplosion.hurtEntities`: creative flyers get no knockback.
            if entity_base
                .get_player()
                .is_some_and(|player| player.is_creative() && player.is_flying())
            {
                continue;
            }
            // A living entity's goes through `EntityKnockbackEvent`
            let knockback = if entity_base.get_living_entity().is_some() {
                let Some(knockback) =
                    entity.fire_knockback_events(knockback_power, knockback, None)
                else {
                    continue;
                };
                knockback
            } else {
                knockback
            };
            // Vanilla `ClientboundExplodePacket` knockback is ADDED to the player's own
            // client motion. A player's server-side `velocity` is stale (their motion is
            // client-driven), so sending `velocity + knockback` replaced the real motion
            // and wind charges / Wind Burst launched far too low. Build on the client's
            // last reported motion instead.
            if entity_base.get_player().is_some() {
                entity.set_velocity(entity.known_movement() + knockback);
            } else {
                entity.add_velocity(knockback);
            }
            // Vanilla `ServerPlayer.setLastExplosion`: a launched player is watched until landing.
            if let Some(player) = entity_base.get_player()
                && knockback_power > 0.0
            {
                player.begin_explosion_fall_tracking(self.pos, self.source_type);
                player.on_explosion_hit(self.source_type);
            }
        }
    }

    /// Vanilla `ServerExplosion.getSeenPercent`: fraction of the entity's
    /// bounding-box sample points that have a clear line of sight to the
    /// explosion centre.
    ///
    /// A `tracing` span is opened for every call so the caller can be profiled
    /// with any `tracing`-compatible subscriber (e.g. `tracing-flame`,
    /// `tokio-console`).  The span carries the number of rays cast so hot
    /// paths are easy to spot in a flamegraph.
    fn calculate_exposure(
        explosion_pos: &Vector3<f64>,
        entity: &Entity,
        world: &Arc<World>,
    ) -> f32 {
        let bbox = entity.bounding_box.load();

        let step_x = 1.0 / ((bbox.max.x - bbox.min.x) * 2.0 + 1.0);
        let step_y = 1.0 / ((bbox.max.y - bbox.min.y) * 2.0 + 1.0);
        let step_z = 1.0 / ((bbox.max.z - bbox.min.z) * 2.0 + 1.0);

        if step_x < 0.0 || step_y < 0.0 || step_z < 0.0 {
            return 0.0;
        }

        let offset_x = (1.0 - (1.0 / step_x).floor() * step_x) / 2.0;
        let offset_z = (1.0 - (1.0 / step_z).floor() * step_z) / 2.0;

        let mut visible_points = 0;
        let mut total_points = 0u32;

        let mut k = 0.0;
        while k <= 1.0 {
            let mut l = 0.0;
            while l <= 1.0 {
                let mut m = 0.0;
                while m <= 1.0 {
                    let n = bbox.min.x + (bbox.max.x - bbox.min.x) * k;
                    let o = bbox.min.y + (bbox.max.y - bbox.min.y) * l;
                    let p = bbox.min.z + (bbox.max.z - bbox.min.z) * m;

                    let vec3d = Vector3::new(n + offset_x, o, p + offset_z);

                    if world
                        .clip(&rocketmc_world::clip::ClipContext::new(
                            vec3d,
                            *explosion_pos,
                            rocketmc_world::clip::ClipBlock::Collider,
                            rocketmc_world::clip::ClipFluid::None,
                        ))
                        .is_miss
                    {
                        visible_points += 1;
                    }

                    total_points += 1;
                    m += step_z;
                }
                l += step_y;
            }
            k += step_x;
        }

        // Instrument: open a span *after* we know total_points so the value
        // is recorded in the span metadata without blocking on the grid walk.
        // The span is immediately closed, so it appears as a point event in
        // flamegraph subscribers and as a microsecond-resolution histogram
        // in span-aggregating subscribers.
        let _span = trace_span!(
            "explosion::calculate_exposure",
            rays = total_points,
            visible = visible_points,
        )
        .entered();

        if total_points == 0 {
            return 0.0;
        }

        visible_points as f32 / total_points as f32
    }

    /// Vanilla `BaseFireBlock.getState`: soul fire on a soul fire base block,
    /// otherwise `FireBlock.getStateForPlacement`.
    fn get_base_fire_state(world: &Arc<World>, pos: &BlockPos) -> BlockStateId {
        if FireBlockBase::is_soul_fire(world, pos) {
            return Block::SOUL_FIRE.default_state.id;
        }
        FireBlock.get_state_for_position(world.as_ref(), &Block::FIRE, pos)
    }

    /// Vanilla `ServerExplosion.createFire`: a third of the surviving target
    /// positions above a solid-render block catches fire.
    fn create_fire(
        &self,
        world: &Arc<World>,
        blocks: &FxHashMap<BlockPos, (&'static Block, &'static BlockState)>,
    ) {
        for pos in blocks.keys() {
            if rand::rng().random_range(0..3) != 0
                || !world.get_block_state(pos).is_air()
                || !world.get_block_state(&pos.down()).is_solid_render()
            {
                continue;
            }
            let state = Self::get_base_fire_state(world, pos);
            world.set_block_state(pos, state, BlockFlags::NOTIFY_ALL);
        }
    }

    /// Entity damage and knockback run first, inline in tick order, so TNT cannon
    /// physics stay vanilla-accurate. Terrain changes are then applied immediately (like
    /// vanilla); the per-tick cost is bounded by `World::try_reserve_tnt_explosion`
    /// (count and time budgets) rather than by deferring block writes.
    ///
    /// **Deduplication**: when `dedup_cache` is supplied, an explosion of the same power
    /// at the same block that already destroyed nothing this tick skips the 1 352-ray
    /// sweep. The cache is cleared whenever any explosion destroys a block, and the shortcut
    /// is not used for fire explosions or custom damage calculators. Rays use a random
    /// strength per explosion, so this is an optimisation that can differ from vanilla only
    /// for a blast that would just barely have broken a block.
    ///
    /// Returns the number of blocks removed.
    pub fn explode(
        &self,
        world: &Arc<World>,
        dedup_cache: Option<&mut ExplosionDeduplicationCache>,
    ) -> u32 {
        // ── Phase 1: entity damage & knockback ─────────────────────────────
        // Runs inline, in tick order, so TNT cannon knockback vectors are
        // computed against the same entity positions as vanilla.
        self.damage_entities(world);

        // ── Phase 2: terrain mutation ───────────────────────────────────────
        match self.block_interaction {
            BlockInteraction::Keep => {
                if self.fire {
                    let blocks = self.get_blocks_to_destroy(world);
                    // Fire placement is a terrain mutation; defer it like block
                    // destruction so lighting and packet flushing happen once.
                    self.create_fire(world, &blocks);
                }
                0
            }
            BlockInteraction::TriggerBlock => {
                let blocks = self.get_blocks_to_destroy(world);
                for (pos, (block, _state)) in &blocks {
                    let rocketmc_block = world.block_registry.get_rocketmc_block(block.id);
                    if let Some(rocketmc_block) = rocketmc_block {
                        rocketmc_block.explode(ExplodeArgs {
                            world,
                            block,
                            position: pos,
                            owner: self
                                .cause
                                .as_ref()
                                .map(|cause| cause.get_entity().entity_uuid),
                        });
                    }
                }
                if self.fire {
                    self.create_fire(world, &blocks);
                }
                0
            }
            BlockInteraction::Destroy | BlockInteraction::DestroyWithDecay => {
                let center_pos = BlockPos::floored(self.pos.x, self.pos.y, self.pos.z);
                let mut event =
                    crate::plugin::api::events::block::block_explode::BlockExplodeEvent::new(
                        center_pos,
                        if self.power > 0.0 {
                            1.0 / self.power
                        } else {
                            1.0
                        },
                    );
                if let Some(server) = world.server.upgrade() {
                    server.plugin_manager.fire_blocking(&server, &mut event);
                }
                if event.cancelled {
                    return 0;
                }

                // Deduplication: an explosion of the same power at the same block that
                // already destroyed nothing this tick will destroy nothing again, as long as
                // no other explosion has changed terrain since (any explosion that destroys
                // blocks clears the cache below). Explosions with a custom calculator never
                // share entries because their resistance rules differ.
                let dedup_key = (
                    center_pos.0.x,
                    center_pos.0.y,
                    center_pos.0.z,
                    self.power.to_bits(),
                );
                let dedup_allowed = self.damage_calculator.is_none() && !self.fire;
                if dedup_allowed
                    && dedup_cache.as_deref().and_then(|c| c.get(&dedup_key)) == Some(&false)
                {
                    return 0;
                }

                let blocks = self.get_blocks_to_destroy(world);
                let destroyed_count = blocks
                    .iter()
                    .filter(|(_, (_, state))| !state.is_air())
                    .count();

                if let Some(cache) = dedup_cache {
                    if destroyed_count > 0 {
                        // Terrain is about to change: earlier "nothing to destroy" results
                        // may no longer hold anywhere.
                        cache.clear();
                    } else if dedup_allowed {
                        cache.insert(dedup_key, false);
                    }
                }

                let decay_drops = self.block_interaction == BlockInteraction::DestroyWithDecay;
                let explosion_radius = decay_drops.then_some(self.power);

                for (pos, (block, state)) in &blocks {
                    // Vanilla `onExplosionHit` skips air positions entirely.
                    if state.is_air() {
                        continue;
                    }

                    let rocketmc_block = world.block_registry.get_rocketmc_block(block.id);

                    if rocketmc_block.is_none_or(|s| s.should_drop_items_on_explosion()) {
                        let is_raining = world.is_raining();
                        let is_thundering = world.is_thundering();
                        let params = LootContextParameters {
                            block_state: Some(state),
                            explosion_radius,
                            position: Some(rocketmc_util::math::vector3::Vector3::new(
                                pos.0.x as f64,
                                pos.0.y as f64,
                                pos.0.z as f64,
                            )),
                            world_time: world.level_info.load().day_time as u64,
                            is_raining: Some(is_raining),
                            is_thundering: Some(is_thundering),
                            ..Default::default()
                        };
                        drop_loot(world, block, pos, false, &params);
                    }

                    world.set_block_state(pos, BlockStateId::AIR, BlockFlags::NOTIFY_ALL);
                    world.close_container_screens_at(pos);

                    if let Some(rocketmc_block) = rocketmc_block {
                        rocketmc_block.explode(ExplodeArgs {
                            world,
                            block,
                            position: pos,
                            owner: self
                                .cause
                                .as_ref()
                                .map(|cause| cause.get_entity().entity_uuid),
                        });
                    }
                }
                if self.fire {
                    self.create_fire(world, &blocks);
                }
                blocks.len() as u32
            }
        }
    }
}

/// Vanilla `RespawnAnchorBlock.explode` calculator: when water is next to or
/// above the anchor, the anchor's own (now empty) position resists like water.
pub struct RespawnAnchorExplosionCalculator {
    pub anchor: BlockPos,
    pub in_water: bool,
}

impl ExplosionDamageCalculator for RespawnAnchorExplosionCalculator {
    fn get_block_explosion_resistance(
        &self,
        _explosion: &Explosion,
        _world: &World,
        pos: &BlockPos,
        block: &Block,
        fluid: &rocketmc_data::fluid::FluidState,
    ) -> Option<f32> {
        if *pos == self.anchor && self.in_water {
            return Some(rocketmc_data::fluid::Fluid::WATER.states[0].blast_resistance);
        }
        if block.default_state.is_air() && fluid.is_empty {
            None
        } else {
            Some(fluid.blast_resistance.max(block.blast_resistance))
        }
    }
}

#[must_use]
fn explosion_damage_type(causing_entity: Option<&'static EntityType>) -> DamageType {
    if causing_entity == Some(&EntityType::WITHER) {
        DamageType::PLAYER_EXPLOSION
    } else {
        DamageType::EXPLOSION
    }
}

#[cfg(test)]
mod tests {
    use super::{Explosion, explosion_damage_type};
    use rocketmc_data::Block;
    use rocketmc_data::{damage::DamageType, entity::EntityType};

    #[test]
    fn wither_explosions_use_the_player_attributed_damage_message() {
        assert_eq!(
            explosion_damage_type(Some(&EntityType::WITHER)),
            DamageType::PLAYER_EXPLOSION
        );
        assert_eq!(
            explosion_damage_type(Some(&EntityType::WITHER)).message_id,
            "explosion.player"
        );
        assert_eq!(
            explosion_damage_type(Some(&EntityType::CREEPER)),
            DamageType::EXPLOSION
        );
        assert_eq!(explosion_damage_type(None), DamageType::EXPLOSION);
    }

    #[test]
    fn tnt_minecart_rail_protection_covers_every_rail_type() {
        for rail in [
            &Block::RAIL,
            &Block::POWERED_RAIL,
            &Block::DETECTOR_RAIL,
            &Block::ACTIVATOR_RAIL,
        ] {
            assert!(Explosion::is_rail(rail));
        }
        assert!(!Explosion::is_rail(&Block::STONE));
    }

    // ── Deduplication cache logic ─────────────────────────────────────────────

    /// A cache entry of `false` means 0 blocks were destroyed the first time,
    /// so a subsequent explosion at the same quantized position can be skipped.
    #[test]
    fn dedup_cache_zero_result_suppresses_later_explosion() {
        use super::ExplosionDeduplicationCache;

        let mut cache: ExplosionDeduplicationCache = Default::default();
        let key = (0_i32, 64_i32, 0_i32, 4.0_f32.to_bits());

        // Record that the first explosion at this position destroyed 0 blocks.
        cache.insert(key, false);

        // The skip condition is: entry exists AND value is `false`.
        assert_eq!(cache.get(&key), Some(&false));
    }

    /// A cache entry of `true` means blocks were destroyed; re-run required.
    #[test]
    fn dedup_cache_nonzero_result_does_not_suppress() {
        use super::ExplosionDeduplicationCache;

        let mut cache: ExplosionDeduplicationCache = Default::default();
        let key = (10_i32, 64_i32, -5_i32, 4.0_f32.to_bits());

        cache.insert(key, true);

        assert_ne!(cache.get(&key), Some(&false));
    }

    /// Different quantized positions are independent entries.
    #[test]
    fn dedup_cache_different_positions_are_independent() {
        use super::ExplosionDeduplicationCache;

        let mut cache: ExplosionDeduplicationCache = Default::default();
        cache.insert((0, 64, 0, 0), false);
        cache.insert((1, 64, 0, 0), true);

        assert_eq!(cache.get(&(0, 64, 0, 0)), Some(&false));
        assert_eq!(cache.get(&(1, 64, 0, 0)), Some(&true));
        assert_eq!(cache.get(&(2, 64, 0, 0)), None);
    }

    /// Clearing the cache (simulating a tick boundary) removes all entries.
    #[test]
    fn dedup_cache_clear_removes_all_entries() {
        use super::ExplosionDeduplicationCache;

        let mut cache: ExplosionDeduplicationCache = Default::default();
        cache.insert((0, 64, 0, 0), false);
        cache.insert((1, 64, 0, 0), true);
        cache.clear();

        assert!(cache.is_empty());
    }
}
