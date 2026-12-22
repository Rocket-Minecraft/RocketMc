use std::io::Write;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU8, Ordering},
};

use rocketmc_data::attributes::Attributes;
use rocketmc_data::data_component::DataComponent;
use rocketmc_data::data_component_impl::{
    DataComponentImpl, EquipmentSlot, EquippableImpl, ProfileImpl,
};
use rocketmc_data::entity::{EntityPose, EntityType};
use rocketmc_data::item_stack::ItemStack;
use rocketmc_nbt::{compound::NbtCompound, tag::NbtTag};
use rocketmc_protocol::{
    codec::var_int::VarInt,
    java::client::play::MetadataSerializer,
    ser::{NetworkWriteExt, WritingError},
};
use rocketmc_util::{math::vector3::Vector3, text::TextComponent};

use crate::entity::{Entity, EntityBase, living::LivingEntity, player::Player};
use crate::server::Server;

const ALL_SKIN_LAYERS: u8 = 0x7f;

const HIDDEN_LAYER_NAMES: [(&str, u8); 7] = [
    ("cape", 0x01),
    ("jacket", 0x02),
    ("left_sleeve", 0x04),
    ("right_sleeve", 0x08),
    ("left_pants_leg", 0x10),
    ("right_pants_leg", 0x20),
    ("hat", 0x40),
];

#[derive(Clone)]
struct ProfileMetadata(ProfileImpl);

impl MetadataSerializer for ProfileMetadata {
    fn write_metadata(
        &self,
        writer: &mut impl Write,
        _version: &rocketmc_util::version::JavaMinecraftVersion,
    ) -> Result<(), WritingError> {
        let profile = &self.0;
        let complete = profile.texture.is_some()
            || profile.cape.is_some()
            || profile.elytra.is_some()
            || profile.model.is_some();

        if complete {
            // ResolvableProfile complete variant: GameProfile followed by optional
            // body/cape/elytra texture identifiers and the optional model enum.
            writer.write_var_int(&VarInt(1))?;
            for part in profile.id.unwrap_or([0; 4]) {
                writer.write_all(&part.to_be_bytes())?;
            }
            writer.write_string(profile.name.as_deref().unwrap_or_default())?;
            write_profile_properties(writer, &profile.properties)?;
            write_optional_string(writer, profile.texture.as_deref())?;
            write_optional_string(writer, profile.cape.as_deref())?;
            write_optional_string(writer, profile.elytra.as_deref())?;
            let model = match profile.model.as_deref() {
                Some("wide") => Some(0),
                Some("slim") => Some(1),
                _ => None,
            };
            writer.write_bool(model.is_some())?;
            if let Some(model) = model {
                writer.write_var_int(&VarInt(model))?;
            }
        } else {
            // ResolvableProfile partial variant: optional name/UUID plus properties.
            writer.write_var_int(&VarInt(0))?;
            writer.write_bool(profile.name.is_some())?;
            if let Some(name) = &profile.name {
                writer.write_string(name)?;
            }
            writer.write_bool(profile.id.is_some())?;
            if let Some(id) = profile.id {
                for part in id {
                    writer.write_all(&part.to_be_bytes())?;
                }
            }
            write_profile_properties(writer, &profile.properties)?;
        }
        Ok(())
    }
}

fn write_optional_string(writer: &mut impl Write, value: Option<&str>) -> Result<(), WritingError> {
    writer.write_bool(value.is_some())?;
    if let Some(value) = value {
        writer.write_string(value)?;
    }
    Ok(())
}

fn write_profile_properties(
    writer: &mut impl Write,
    properties: &[rocketmc_data::data_component_impl::ProfileProperty],
) -> Result<(), WritingError> {
    writer.write_var_int(&VarInt(properties.len() as i32))?;
    for property in properties {
        writer.write_string(&property.name)?;
        writer.write_string(&property.value)?;
        write_optional_string(writer, property.signature.as_deref())?;
    }
    Ok(())
}

fn hidden_layers_to_mask(layers: &[NbtTag]) -> u8 {
    let mut visible = ALL_SKIN_LAYERS;
    for layer in layers {
        let NbtTag::String(name) = layer else {
            continue;
        };
        if let Some((_, bit)) = HIDDEN_LAYER_NAMES
            .iter()
            .find(|(known, _)| *known == &**name)
        {
            visible &= !bit;
        }
    }
    visible
}

fn mask_to_hidden_layers(mask: u8) -> Vec<NbtTag> {
    HIDDEN_LAYER_NAMES
        .iter()
        .filter(|(_, bit)| mask & *bit == 0)
        .map(|(name, _)| NbtTag::String(Box::from(*name)))
        .collect()
}

fn pose_from_name(name: &str) -> EntityPose {
    match name {
        "crouching" => EntityPose::Crouching,
        "swimming" => EntityPose::Swimming,
        "fall_flying" => EntityPose::FallFlying,
        "sleeping" => EntityPose::Sleeping,
        _ => EntityPose::Standing,
    }
}

const fn pose_to_name(pose: EntityPose) -> &'static str {
    match pose {
        EntityPose::Crouching => "crouching",
        EntityPose::Swimming => "swimming",
        EntityPose::FallFlying => "fall_flying",
        EntityPose::Sleeping => "sleeping",
        _ => "standing",
    }
}

/// `HumanoidArm` is encoded as 0=left and 1=right in entity metadata.
const fn main_hand_metadata(left_handed: bool) -> VarInt {
    VarInt(if left_handed { 0 } else { 1 })
}

/// A player-shaped, non-AI living entity used for static player avatars.
///
/// The underlying `LivingEntity` supplies vanilla living attributes, equipment,
/// effects, damage handling and persistence. This wrapper owns the mannequin's
/// profile, skin-layer, pose, description and immovability state.
pub struct MannequinEntity {
    pub living_entity: LivingEntity,
    profile: Mutex<ProfileImpl>,
    left_handed: AtomicBool,
    visible_skin_layers: AtomicU8,
    immovable: AtomicBool,
    description: Mutex<Option<TextComponent>>,
    hide_description: AtomicBool,
}

impl MannequinEntity {
    pub fn new(entity: Entity) -> Self {
        Self {
            living_entity: LivingEntity::new(entity),
            profile: Mutex::new(ProfileImpl::default()),
            left_handed: AtomicBool::new(false),
            visible_skin_layers: AtomicU8::new(ALL_SKIN_LAYERS),
            immovable: AtomicBool::new(false),
            description: Mutex::new(None),
            hide_description: AtomicBool::new(false),
        }
    }

    pub fn set_profile(&self, profile: ProfileImpl) {
        *self
            .profile
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = profile.clone();
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_PROFILE,
            ProfileMetadata(profile),
        );
    }

    pub fn set_left_handed(&self, left_handed: bool) {
        self.left_handed.store(left_handed, Ordering::Relaxed);
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_PLAYER_MAIN_HAND,
            main_hand_metadata(left_handed),
        );
    }

    pub fn set_hidden_layers(&self, layers: &[NbtTag]) {
        let visible = hidden_layers_to_mask(layers);
        self.visible_skin_layers.store(visible, Ordering::Relaxed);
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_PLAYER_MODE_CUSTOMISATION,
            visible as i8,
        );
    }

    pub fn set_immovable(&self, immovable: bool) {
        self.immovable.store(immovable, Ordering::Relaxed);
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_IMMOVABLE,
            immovable,
        );
        if immovable {
            self.get_entity().velocity.store(Vector3::default());
        }
    }

    pub fn set_description(&self, description: Option<TextComponent>, hidden: bool) {
        *self
            .description
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = description;
        self.hide_description.store(hidden, Ordering::Relaxed);
        self.sync_description();
    }

    fn sync_description(&self) {
        let hidden = self.hide_description.load(Ordering::Relaxed);
        let description = if hidden {
            None
        } else {
            self.description
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
                .or_else(|| {
                    Some(TextComponent::translate(
                        "entity.minecraft.mannequin.label",
                        [],
                    ))
                })
        };
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_DESCRIPTION,
            description,
        );
    }

    fn can_move(&self) -> bool {
        !self.immovable.load(Ordering::Relaxed)
    }
}

impl EntityBase for MannequinEntity {
    fn get_entity(&self) -> &Entity {
        &self.living_entity.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        Some(&self.living_entity)
    }

    fn get_component(&self, component: DataComponent) -> Option<Box<dyn DataComponentImpl>> {
        if component == DataComponent::Profile {
            Some(
                self.profile
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone()
                    .to_dyn(),
            )
        } else {
            None
        }
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }

    fn init_data_tracker(&self) {
        // Preserve the common living/entity defaults before adding mannequin metadata.
        EntityBase::init_data_tracker(&self.living_entity);
        let profile = self
            .profile
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_PROFILE,
            ProfileMetadata(profile),
        );
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_PLAYER_MAIN_HAND,
            main_hand_metadata(self.left_handed.load(Ordering::Relaxed)),
        );
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_PLAYER_MODE_CUSTOMISATION,
            self.visible_skin_layers.load(Ordering::Relaxed) as i8,
        );
        self.get_entity().set_synced_data(
            rocketmc_data::tracked_data::mannequin::DATA_IMMOVABLE,
            self.immovable.load(Ordering::Relaxed),
        );
        self.sync_description();
    }

    fn tick(&self, caller: &dyn EntityBase, server: &Server) {
        if !self.can_move() {
            self.get_entity().velocity.store(Vector3::default());
            self.living_entity.movement_input.store(Vector3::default());
        }
        self.living_entity.tick(caller, server);
    }

    fn get_gravity(&self) -> f64 {
        if self.can_move() {
            self.living_entity.get_attribute_value(&Attributes::GRAVITY)
        } else {
            0.0
        }
    }

    fn is_immobile(&self) -> bool {
        !self.can_move() || self.living_entity.is_dead_or_dying()
    }

    fn is_pushed_by_fluids(&self) -> bool {
        self.can_move()
    }

    fn interact(&self, player: &Arc<Player>, item_stack: &mut ItemStack) -> bool {
        if item_stack.is_empty() || !self.get_entity().is_alive() {
            return false;
        }

        let equippable = item_stack.get_data_component::<EquippableImpl>();
        let equip_sound = equippable
            .as_ref()
            .map(|component| component.equip_sound.clone());
        let slot: EquipmentSlot = if let Some(equippable) = &equippable {
            if !equippable.equip_on_interact {
                return false;
            }
            (*equippable.slot).clone()
        } else {
            EquipmentSlot::MAIN_HAND
        };

        if !crate::entity::mob::equipment::is_equippable_in_slot(
            &EntityType::MANNEQUIN,
            item_stack,
            &slot,
        ) {
            return false;
        }

        let mut equipment = self
            .living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !equipment.get(&slot).is_empty() {
            return false;
        }
        let equipped = item_stack.split_unless_creative(player.gamemode.load(), 1);
        equipment.put(&slot, equipped.clone());
        drop(equipment);
        self.living_entity
            .send_equipment_changes(&[(slot, equipped)]);
        let entity = self.get_entity();
        let world = entity.world.load();
        if let Some(equip_sound) = equip_sound
            && !entity.is_silent()
        {
            world.play_sound_event(
                &equip_sound,
                rocketmc_data::sound::SoundCategory::Neutral,
                &entity.pos.load(),
            );
        }
        world.emit_game_event(
            rocketmc_data::game_event::GameEvent::Equip.name(),
            entity.pos.load(),
        );
        true
    }

    fn write_custom_nbt(&self, nbt: &mut NbtCompound) {
        let profile = self
            .profile
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        nbt.put("profile", profile.write_data());
        nbt.put_string(
            "main_hand",
            if self.left_handed.load(Ordering::Relaxed) {
                "left".to_string()
            } else {
                "right".to_string()
            },
        );
        nbt.put_list(
            "hidden_layers",
            mask_to_hidden_layers(self.visible_skin_layers.load(Ordering::Relaxed)),
        );
        nbt.put_string(
            "pose",
            pose_to_name(self.get_entity().pose.load()).to_string(),
        );
        if self.immovable.load(Ordering::Relaxed) {
            nbt.put_bool("immovable", true);
        }
        if let Some(description) = self
            .description
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            nbt.put(
                "description",
                NbtTag::Compound(description.0.to_nbt_compound()),
            );
        }
        if self.hide_description.load(Ordering::Relaxed) {
            nbt.put_bool("hide_description", true);
        }
    }

    fn read_custom_nbt(&self, nbt: &NbtCompound) {
        let profile = nbt
            .get("profile")
            .and_then(ProfileImpl::read_data)
            .unwrap_or_default();
        self.set_profile(profile);

        self.set_left_handed(nbt.get_string("main_hand") == Some("left"));
        self.set_hidden_layers(nbt.get_list("hidden_layers").unwrap_or_default());

        if let Some(pose) = nbt.get_string("pose") {
            self.get_entity().set_pose(pose_from_name(pose));
        }
        self.set_immovable(nbt.get_bool("immovable") == Some(true));
        let description = nbt.get("description").map(TextComponent::from_nbt);
        self.set_description(description, nbt.get_bool("hide_description") == Some(true));
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ALL_SKIN_LAYERS, ProfileMetadata, hidden_layers_to_mask, main_hand_metadata,
        mask_to_hidden_layers, pose_from_name,
    };
    use rocketmc_data::data_component_impl::ProfileImpl;
    use rocketmc_data::entity::EntityPose;
    use rocketmc_nbt::tag::NbtTag;
    use rocketmc_protocol::java::client::play::MetadataSerializer;
    use rocketmc_util::version::JavaMinecraftVersion;

    #[test]
    fn hidden_skin_layers_round_trip_preserves_all_layer_bits() {
        let hidden = vec![NbtTag::String("hat".into()), NbtTag::String("cape".into())];
        let visible = hidden_layers_to_mask(&hidden);
        assert_eq!(visible, ALL_SKIN_LAYERS & !0x41);
        let encoded = mask_to_hidden_layers(visible);
        assert_eq!(hidden_layers_to_mask(&encoded), visible);
    }

    #[test]
    fn mannequin_pose_parser_accepts_only_supported_poses() {
        assert!(matches!(pose_from_name("standing"), EntityPose::Standing));
        assert!(matches!(pose_from_name("crouching"), EntityPose::Crouching));
        assert!(matches!(pose_from_name("sleeping"), EntityPose::Sleeping));
        assert!(matches!(pose_from_name("unexpected"), EntityPose::Standing));
    }

    #[test]
    fn mannequin_main_hand_metadata_uses_humanoid_arm_ids() {
        assert_eq!(main_hand_metadata(true).0, 0); // LEFT
        assert_eq!(main_hand_metadata(false).0, 1); // RIGHT
    }

    #[test]
    fn empty_profile_uses_partial_resolvable_profile_wire_shape() {
        let metadata = ProfileMetadata(ProfileImpl::default());
        let mut bytes = Vec::new();
        metadata
            .write_metadata(&mut bytes, &JavaMinecraftVersion::V_26_3)
            .unwrap();
        // Kind=partial, no name, no UUID, zero properties.
        assert_eq!(bytes, vec![0, 0, 0, 0]);
    }
}
