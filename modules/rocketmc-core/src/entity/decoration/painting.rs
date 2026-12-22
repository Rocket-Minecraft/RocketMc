use core::f32;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::entity::decoration::item_frame::ItemFrameEntity;
use crate::entity::player::Player;
use crate::entity::{Entity, EntityBase, living::LivingEntity};
use rocketmc_data::BlockDirection;
use rocketmc_data::damage::DamageType;
use rocketmc_data::item::Item;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::painting_variant::PaintingVariant;
use rocketmc_data::sound::{Sound, SoundCategory};
use rocketmc_nbt::compound::NbtCompound;
use rocketmc_protocol::codec::var_int::VarInt;
use rocketmc_protocol::java::client::play::Metadata;
use rocketmc_util::math::boundingbox::BoundingBox;
use rocketmc_util::math::position::BlockPos;
use rocketmc_util::math::vector3::Vector3;
use rocketmc_util::version::JavaMinecraftVersion;

/// The world stores a painting facing as a horizontal value: 0 south, 1 west,
/// 2 north, 3 east (`Direction.get2DDataValue`). The entity data, and the spawn
/// packet built from it, use the 3D index instead: north 2, south 3, west 4,
/// east 5. Sending the raw horizontal value makes the client read 0 as down,
/// fail the horizontal check in `HangingEntity.setDirection` and disconnect.
const fn facing_from_horizontal(value: u8) -> BlockDirection {
    match value & 3 {
        1 => BlockDirection::West,
        2 => BlockDirection::North,
        3 => BlockDirection::East,
        _ => BlockDirection::South,
    }
}

/// Vanilla reads the field with `getByte`, which yields 0 (south) when it is
/// absent, so a partial entity file keeps a horizontal default.
fn facing_from_nbt(nbt: &NbtCompound) -> BlockDirection {
    facing_from_horizontal(nbt.get_byte("facing").unwrap_or(0) as u8)
}

const fn facing_to_horizontal(direction: BlockDirection) -> u8 {
    match direction {
        BlockDirection::West => 1,
        BlockDirection::North => 2,
        BlockDirection::East => 3,
        _ => 0,
    }
}

pub struct PaintingEntity {
    pub entity: Entity,
    variant_id: AtomicU32,
}

impl PaintingEntity {
    #[must_use]
    pub const fn new(entity: Entity) -> Self {
        Self::new_with_variant(entity, PaintingVariant::Alban)
    }

    #[must_use]
    pub const fn new_with_variant(entity: Entity, variant: PaintingVariant) -> Self {
        Self {
            entity,
            variant_id: AtomicU32::new(variant.id()),
        }
    }

    #[must_use]
    pub fn variant(&self) -> PaintingVariant {
        let id = self.variant_id.load(Ordering::Relaxed);
        PaintingVariant::all()
            .get(id as usize)
            .copied()
            .unwrap_or(PaintingVariant::Alban)
    }

    pub fn set_variant(&self, variant: PaintingVariant) {
        self.variant_id.store(variant.id(), Ordering::Relaxed);
        self.sync_variant();
    }

    pub fn sync_variant(&self) {
        self.entity.set_synced_data(
            rocketmc_data::tracked_data::painting::DATA_PAINTING_VARIANT_ID,
            VarInt(self.variant_id.load(Ordering::Relaxed) as i32),
        );
    }

    /// Calculates the exact floating-point center position for a painting of given width and height (in blocks),
    /// placed on `face` of `location`.
    #[must_use]
    pub fn calculate_center_pos(
        location: BlockPos,
        face: BlockDirection,
        width: u32,
        height: u32,
    ) -> Vector3<f64> {
        let target_pos = location.offset(face.to_offset());
        let face_ccw = face.rotate_counter_clockwise();
        let step_x = f64::from(face.to_offset().x);
        let step_z = f64::from(face.to_offset().z);
        let ccw_step_x = f64::from(face_ccw.to_offset().x);
        let ccw_step_z = f64::from(face_ccw.to_offset().z);

        let mut x = f64::from(target_pos.0.x) + 0.5 - step_x * 0.46875;
        let mut y = f64::from(target_pos.0.y) + 0.5;
        let mut z = f64::from(target_pos.0.z) + 0.5 - step_z * 0.46875;

        let width_offset = if width.is_multiple_of(2) { 0.5 } else { 0.0 };
        let height_offset = if height.is_multiple_of(2) { 0.5 } else { 0.0 };

        x += width_offset * ccw_step_x;
        z += width_offset * ccw_step_z;
        y += height_offset;

        Vector3::new(x, y, z)
    }

    /// The thin box a painting or item frame covers, centred on `center`.
    fn hanging_box(
        center: Vector3<f64>,
        face: BlockDirection,
        width: f64,
        height: f64,
    ) -> BoundingBox {
        const HALF_DEPTH: f64 = 1.0 / 32.0;
        let normal = face.to_offset();
        let half = |axis: i32, size: f64| if axis == 0 { size / 2.0 } else { HALF_DEPTH };
        // For floor and ceiling frames `height` runs along Z instead of Y.
        let half_size = if normal.y == 0 {
            Vector3::new(half(normal.x, width), height / 2.0, half(normal.z, width))
        } else {
            Vector3::new(width / 2.0, HALF_DEPTH, height / 2.0)
        };
        BoundingBox::new(center.sub(&half_size), center.add(&half_size))
    }

    /// Vanilla `HangingEntity.canCoexist`, reversed: whether a painting or item frame with the
    /// same facing already covers part of this area. Map frames count as normal sized.
    #[must_use]
    pub fn overlaps_hanging(
        world: &crate::world::World,
        center: Vector3<f64>,
        face: BlockDirection,
        width: f64,
        height: f64,
    ) -> bool {
        let area = Self::hanging_box(center, face, width, height);
        // Paintings reach a few blocks past their position, so search wider than `area`.
        world
            .get_entities_at_box(&area.expand(4.0, 4.0, 4.0))
            .iter()
            .any(|other| {
                let pos = other.get_entity().pos.load();
                let other_box = if let Some(painting) = other.cast_any().downcast_ref::<Self>() {
                    let index = painting.entity.data.load(Ordering::Relaxed) as u8;
                    let other_face =
                        BlockDirection::from_index(index).unwrap_or(BlockDirection::South);
                    let variant = painting.variant();
                    (other_face == face).then(|| {
                        Self::hanging_box(
                            pos,
                            face,
                            f64::from(variant.width()),
                            f64::from(variant.height()),
                        )
                    })
                } else {
                    other
                        .cast_any()
                        .downcast_ref::<ItemFrameEntity>()
                        .filter(|frame| frame.get_facing() == face)
                        .map(|_| Self::hanging_box(pos, face, 0.75, 0.75))
                };
                other_box.is_some_and(|other_box| area.intersects(&other_box))
            })
    }

    /// Checks if a painting of the specified variant fits on the wall at `location` facing `face`.
    /// The wall blocks behind the painting must be solid, and the blocks in front must not be solid.
    #[must_use]
    pub fn painting_fits(
        world: &crate::world::World,
        location: BlockPos,
        face: BlockDirection,
        variant: PaintingVariant,
    ) -> bool {
        let width = variant.width();
        let height = variant.height();
        let face_ccw = face.rotate_counter_clockwise();
        let ccw_offset = face_ccw.to_offset();
        let face_offset = face.to_offset();

        let k = -((width as i32 - 1) / 2);
        let l = -((height as i32 - 1) / 2);

        for x_idx in 0..width {
            for y_idx in 0..height {
                let wall_pos = BlockPos(Vector3::new(
                    location.0.x + ccw_offset.x * (x_idx as i32 + k),
                    location.0.y + (y_idx as i32 + l),
                    location.0.z + ccw_offset.z * (x_idx as i32 + k),
                ));
                let front_pos = wall_pos.offset(face_offset);

                let wall_state = world.get_block_state(&wall_pos);
                if !wall_state.is_solid() {
                    return false;
                }

                let front_state = world.get_block_state(&front_pos);
                if front_state.is_solid() {
                    return false;
                }
            }
        }
        !Self::overlaps_hanging(
            world,
            Self::calculate_center_pos(location, face, width, height),
            face,
            f64::from(width),
            f64::from(height),
        )
    }

    /// Chooses a placeable painting variant that fits the wall at `location` facing `face`.
    /// Matches vanilla Minecraft: filters to variants that fit, selects the subset with
    /// the largest area (width * height), and randomly picks one from that subset.
    #[must_use]
    pub fn choose_variant(
        world: &crate::world::World,
        location: BlockPos,
        face: BlockDirection,
    ) -> Option<PaintingVariant> {
        use rand::seq::IndexedRandom;

        let mut fitting_variants = Vec::new();
        let mut max_area = 0;

        for &variant in PaintingVariant::all_placeable() {
            if Self::painting_fits(world, location, face, variant) {
                let area = variant.width() * variant.height();
                if area > max_area {
                    max_area = area;
                    fitting_variants.clear();
                    fitting_variants.push(variant);
                } else if area == max_area {
                    fitting_variants.push(variant);
                }
            }
        }

        let mut rng = rand::rng();
        fitting_variants.choose(&mut rng).copied()
    }

    /// Vanilla `HangingEntity.survives` (support part): every block behind the painting must be
    /// solid, or a repeater/comparator for a painting on a wall. The anchor (the block in front of
    /// the wall, where placement started) is rebuilt from the centre `calculate_center_pos` gave.
    /// Overlap is only checked at placement, not here.
    fn support_intact(&self) -> bool {
        let world = self.entity.world.load_full();
        let index = self.entity.data.load(Ordering::Relaxed) as u8;
        let face = BlockDirection::from_index(index).unwrap_or(BlockDirection::South);
        let variant = self.variant();
        let (width, height) = (variant.width(), variant.height());
        let ccw = face.rotate_counter_clockwise().to_offset();
        let step = face.to_offset();
        let pos = self.entity.pos.load();
        let w_off = if width.is_multiple_of(2) { 0.5 } else { 0.0 };
        let h_off = if height.is_multiple_of(2) { 0.5 } else { 0.0 };
        let anchor = BlockPos(Vector3::new(
            (pos.x - w_off * f64::from(ccw.x) + f64::from(step.x) * 0.46875).floor() as i32,
            (pos.y - h_off).floor() as i32,
            (pos.z - w_off * f64::from(ccw.z) + f64::from(step.z) * 0.46875).floor() as i32,
        ));
        let k = -((width as i32 - 1) / 2);
        let l = -((height as i32 - 1) / 2);
        for x_idx in 0..width as i32 {
            for y_idx in 0..height as i32 {
                let wall_pos = BlockPos(Vector3::new(
                    anchor.0.x - step.x + ccw.x * (x_idx + k),
                    anchor.0.y + (y_idx + l),
                    anchor.0.z - step.z + ccw.z * (x_idx + k),
                ));
                let (block, state) = world.get_block_and_state(&wall_pos);
                if !(state.is_solid() || crate::block::blocks::redstone::is_diode(block)) {
                    return false;
                }
            }
        }
        true
    }

    fn drop_and_remove(&self, caused_by: Option<&dyn EntityBase>) {
        let entity = &self.entity;
        let world = entity.world.load();
        world.play_sound(
            Sound::EntityPaintingBreak,
            SoundCategory::Blocks,
            &entity.pos.load(),
        );

        let is_creative = caused_by.is_some_and(|c| {
            c.cast_any()
                .downcast_ref::<Player>()
                .is_some_and(Player::is_creative)
        });

        if !is_creative {
            world.drop_stack(&entity.block_pos.load(), ItemStack::new(1, &Item::PAINTING));
        }

        entity.remove();
    }
}

impl EntityBase for PaintingEntity {
    /// Vanilla `HangingEntity.tick`: every 100 ticks the painting checks that its support is
    /// still there and pops off (firing the hanging-break events) when it is not.
    fn tick(&self, caller: &dyn EntityBase, server: &crate::server::Server) {
        self.entity.tick(caller, server);
        if self.entity.tick_count.load(Ordering::Relaxed) % 100 != 0 || !self.entity.is_alive() {
            return;
        }
        if self.support_intact() || !super::hanging_break_allowed(&self.entity, None) {
            return;
        }
        self.drop_and_remove(None);
    }

    fn write_custom_nbt(&self, nbt: &mut NbtCompound) {
        let index = self.entity.data.load(Ordering::Relaxed) as u8;
        let direction = BlockDirection::from_index(index).unwrap_or(BlockDirection::South);
        nbt.put_byte("facing", facing_to_horizontal(direction) as i8);
        let variant_id = self.variant_id.load(Ordering::Relaxed);
        let variant_str =
            self.entity
                .resolve_dynamic_entry_id("minecraft:painting_variant", variant_id, |_id| {
                    self.variant().asset_id().to_string()
                });
        nbt.put_string("variant", variant_str);
    }

    fn read_custom_nbt(&self, nbt: &NbtCompound) {
        let facing = facing_from_nbt(nbt);
        self.entity
            .data
            .store(i32::from(facing.to_index()), Ordering::Relaxed);
        if let Some(variant_str) = nbt
            .get_string("variant")
            .or_else(|| nbt.get_string("Motive"))
            && let Some(raw_id) =
                self.entity
                    .resolve_dynamic_raw_id("minecraft:painting_variant", variant_str, |n| {
                        PaintingVariant::from_name(n).map(|v| v.id())
                    })
        {
            self.variant_id.store(raw_id, Ordering::Relaxed);
            self.sync_variant();
        }
    }

    fn get_entity(&self) -> &Entity {
        &self.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        None
    }

    fn init_data_tracker(&self) {
        self.sync_variant();
    }

    fn java_spawn_metadata(&self, version: JavaMinecraftVersion) -> Option<Box<[u8]>> {
        let mut metadata = Vec::new();
        Metadata::new(
            rocketmc_data::tracked_data::painting::DATA_PAINTING_VARIANT_ID,
            VarInt(self.variant_id.load(Ordering::Relaxed) as i32),
        )
        .write(&mut metadata, &version)
        .ok()?;
        metadata.push(255);
        Some(metadata.into_boxed_slice())
    }

    fn set_variant_name(&self, name: &str) {
        if let Some(variant) = PaintingVariant::from_name(name) {
            self.set_variant(variant);
        } else if let Some(server) = self.entity.world.load().server.upgrade()
            && let Some(raw_id) = server
                .datapack_manager
                .get_dynamic_registry_raw_id("minecraft:painting_variant", name)
        {
            self.variant_id.store(raw_id, Ordering::Relaxed);
            self.sync_variant();
        }
    }

    fn damage_with_context(
        &self,
        _caller: &dyn EntityBase,
        _amount: f32,
        _damage_type: DamageType,
        _position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        _cause: Option<&dyn EntityBase>,
    ) -> bool {
        if !super::hanging_break_allowed(&self.entity, source) {
            return false;
        }
        // `caller` is the painting itself, so the creative-player check in `drop_and_remove`
        // never matched it; vanilla `Painting.dropItem` tests the entity that caused the damage.
        self.drop_and_remove(source);
        true
    }

    fn can_hit(&self) -> bool {
        self.entity.is_alive()
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_and_3d_facings_round_trip() {
        for horizontal in 0u8..4 {
            let direction = facing_from_horizontal(horizontal);
            assert!(direction.is_horizontal(), "{direction:?} is vertical");
            assert_eq!(facing_to_horizontal(direction), horizontal);
        }
    }

    #[test]
    fn south_two_is_not_down_zero() {
        // The old bug: south (0 in the world file) was sent as index 0, which the
        // client reads as down and rejects.
        assert_eq!(facing_from_horizontal(0), BlockDirection::South);
        assert_eq!(facing_from_horizontal(0).to_index(), 3);
    }

    #[test]
    fn missing_facing_defaults_to_south() {
        let nbt = NbtCompound::new();
        assert_eq!(facing_from_nbt(&nbt), BlockDirection::South);
        assert_eq!(facing_from_nbt(&nbt).to_index(), 3);

        let mut with_facing = NbtCompound::new();
        with_facing.put_byte("facing", 1);
        assert_eq!(facing_from_nbt(&with_facing), BlockDirection::West);
    }

    #[test]
    fn out_of_range_values_wrap_into_horizontal_directions() {
        assert!(facing_from_horizontal(4).is_horizontal());
        assert!(facing_from_horizontal(255).is_horizontal());
    }

    #[test]
    fn calculate_center_pos_works() {
        let location = BlockPos(Vector3::new(10, 64, 20));

        // 1x1 painting facing North: placed against block at (10, 64, 20)
        let pos_1x1 = PaintingEntity::calculate_center_pos(location, BlockDirection::North, 1, 1);
        assert_eq!(pos_1x1.x, 10.5);
        assert_eq!(pos_1x1.y, 64.5);
        assert!((pos_1x1.z - 19.96875).abs() < 1e-6);

        // 2x1 painting facing North: width is 2, shifts along counter-clockwise (West = -X)
        let pos_2x1 = PaintingEntity::calculate_center_pos(location, BlockDirection::North, 2, 1);
        assert_eq!(pos_2x1.x, 10.0);
        assert_eq!(pos_2x1.y, 64.5);
        assert!((pos_2x1.z - 19.96875).abs() < 1e-6);

        // 2x2 painting facing North: height is 2, shifts +0.5 along Y
        let pos_2x2 = PaintingEntity::calculate_center_pos(location, BlockDirection::North, 2, 2);
        assert_eq!(pos_2x2.x, 10.0);
        assert_eq!(pos_2x2.y, 65.0);
        assert!((pos_2x2.z - 19.96875).abs() < 1e-6);

        // 4x4 painting facing North
        let pos_4x4 = PaintingEntity::calculate_center_pos(location, BlockDirection::North, 4, 4);
        assert_eq!(pos_4x4.x, 10.0);
        assert_eq!(pos_4x4.y, 65.0);
        assert!((pos_4x4.z - 19.96875).abs() < 1e-6);

        // 1x1 painting facing South: placed on south face of (10, 64, 20) -> target is (10, 64, 21)
        let pos_south = PaintingEntity::calculate_center_pos(location, BlockDirection::South, 1, 1);
        assert_eq!(pos_south.x, 10.5);
        assert_eq!(pos_south.y, 64.5);
        assert!((pos_south.z - 21.03125).abs() < 1e-6);
    }

    #[test]
    fn variant_resolution() {
        assert_eq!(
            PaintingVariant::from_name("minecraft:kebab"),
            Some(PaintingVariant::Kebab)
        );
        assert_eq!(
            PaintingVariant::from_name("kebab"),
            Some(PaintingVariant::Kebab)
        );
        assert_eq!(PaintingVariant::from_name("invalid"), None);
        assert_eq!(PaintingVariant::Kebab.asset_id(), "minecraft:kebab");
    }
}
