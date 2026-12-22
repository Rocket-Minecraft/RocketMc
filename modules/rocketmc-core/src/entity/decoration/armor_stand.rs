use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU8, Ordering};

use crate::entity::{Entity, EntityBase, living::LivingEntity};
use crossbeam::atomic::AtomicCell;
use rocketmc_data::item_stack::ItemStack;
use rocketmc_data::{
    damage::DamageType,
    data_component_impl::{EquipmentSlot, EquipmentType},
    entity::{EntityStatus, EntityType},
    item::Item,
    particle::Particle,
    sound::{Sound, SoundCategory},
    tag::{self, Taggable},
};
use rocketmc_nbt::{compound::NbtCompound, tag::NbtTag};
use rocketmc_protocol::bedrock::server::actor_event::ActorEventID;
use rocketmc_util::math::{
    boundingbox::EntityDimensions, euler_angle::EulerAngle, vector3::Vector3,
};

#[derive(Debug, Clone, Copy)]
pub struct PackedRotation {
    pub head: EulerAngle,
    pub body: EulerAngle,
    pub left_arm: EulerAngle,
    pub right_arm: EulerAngle,
    pub left_leg: EulerAngle,
    pub right_leg: EulerAngle,
}

impl Default for PackedRotation {
    fn default() -> Self {
        Self {
            head: EulerAngle::new(0.0, 0.0, 0.0),
            body: EulerAngle::new(0.0, 0.0, 0.0),
            left_arm: EulerAngle::new(-10.0, 0.0, -10.0),
            right_arm: EulerAngle::new(-15.0, 0.0, 10.0),
            left_leg: EulerAngle::new(-1.0, 0.0, -1.0),
            right_leg: EulerAngle::new(1.0, 0.0, 1.0),
        }
    }
}

impl From<PackedRotation> for NbtTag {
    fn from(val: PackedRotation) -> Self {
        let mut compound = NbtCompound::new();
        compound.put("Head", val.head);
        compound.put("Body", val.body);
        compound.put("LeftArm", val.left_arm);
        compound.put("RightArm", val.right_arm);
        compound.put("LeftLeg", val.left_leg);
        compound.put("RightLeg", val.right_leg);
        Self::Compound(compound)
    }
}

impl From<NbtTag> for PackedRotation {
    #[expect(clippy::unnecessary_fallible_conversions)]
    fn from(tag: NbtTag) -> Self {
        if let NbtTag::Compound(compound) = tag {
            fn get_rotation(
                compound: &NbtCompound,
                key: &'static str,
                default: EulerAngle,
            ) -> EulerAngle {
                compound
                    .get(key)
                    .and_then(|tag| tag.clone().try_into().ok())
                    .unwrap_or(default)
            }

            let default = Self::default();

            Self {
                head: get_rotation(&compound, "Head", default.head),
                body: get_rotation(&compound, "Body", default.body),
                left_arm: get_rotation(&compound, "LeftArm", default.left_arm),
                right_arm: get_rotation(&compound, "RightArm", default.right_arm),
                left_leg: get_rotation(&compound, "LeftLeg", default.left_leg),
                right_leg: get_rotation(&compound, "RightLeg", default.right_leg),
            }
        } else {
            Self::default()
        }
    }
}

pub struct ArmorStandEntity {
    living_entity: LivingEntity,

    armor_stand_flags: AtomicU8,
    last_hit_time: AtomicI64,
    disabled_slots: AtomicI32,

    rotation: AtomicCell<PackedRotation>,
}

impl ArmorStandEntity {
    /// Vanilla `ArmorStand.causeDamage`: armor stands break once their health drops to 0.5.
    fn cause_damage(&self, entity: &Entity, amount: f32) {
        let health = self.living_entity.health.load() - amount;
        if health <= 0.5 {
            self.drop_equipment();
            Self::on_break(entity);
            entity.remove();
        } else {
            self.living_entity.health.store(health);
        }
    }

    pub fn new(entity: Entity) -> Self {
        let living_entity = LivingEntity::new(entity);
        let packed_rotation = PackedRotation::default();

        Self {
            living_entity,
            armor_stand_flags: AtomicU8::new(0),
            last_hit_time: AtomicI64::new(0),
            disabled_slots: AtomicI32::new(0),
            rotation: AtomicCell::new(packed_rotation),
        }
    }

    pub fn set_small(&self, small: bool) {
        self.set_bit_field(ArmorStandFlags::Small, small);
    }

    pub fn is_small(&self) -> bool {
        (self.armor_stand_flags.load(Ordering::Relaxed) & ArmorStandFlags::Small as u8) != 0
    }

    pub fn set_show_arms(&self, show_arms: bool) {
        self.set_bit_field(ArmorStandFlags::ShowArms, show_arms);
    }

    pub fn should_show_arms(&self) -> bool {
        (self.armor_stand_flags.load(Ordering::Relaxed) & ArmorStandFlags::ShowArms as u8) != 0
    }

    pub fn set_hide_base_plate(&self, hide_base_plate: bool) {
        self.set_bit_field(ArmorStandFlags::HideBasePlate, hide_base_plate);
    }

    pub fn should_show_base_plate(&self) -> bool {
        (self.armor_stand_flags.load(Ordering::Relaxed) & ArmorStandFlags::HideBasePlate as u8) == 0
    }

    pub fn set_marker(&self, marker: bool) {
        self.set_bit_field(ArmorStandFlags::Marker, marker);
    }

    pub fn is_marker(&self) -> bool {
        (self.armor_stand_flags.load(Ordering::Relaxed) & ArmorStandFlags::Marker as u8) != 0
    }

    fn set_bit_field(&self, bit_field: ArmorStandFlags, set: bool) {
        let current = self.armor_stand_flags.load(Ordering::Relaxed);
        let new_value = if set {
            current | bit_field as u8
        } else {
            current & !(bit_field as u8)
        };
        self.armor_stand_flags.store(new_value, Ordering::Relaxed);
        self.update_dimensions();
    }

    /// Vanilla `ArmorStand.getDefaultDimensions`: a marker has no size, a small stand half.
    fn update_dimensions(&self) {
        let dimensions = if self.is_marker() {
            EntityDimensions::new(0.0, 0.0, 0.0)
        } else if self.is_small() {
            let size = Entity::type_dimensions(&EntityType::ARMOR_STAND).scale(0.5);
            EntityDimensions::new(size.width, size.height, 0.9875)
        } else {
            Entity::type_dimensions(&EntityType::ARMOR_STAND)
        };
        self.living_entity.entity.set_default_dimensions(dimensions);
    }

    pub fn can_use_slot(&self, slot: &EquipmentSlot) -> bool {
        !matches!(slot, EquipmentSlot::Body(_) | EquipmentSlot::Saddle(_))
            && !self.is_slot_disabled(slot)
    }

    pub fn is_slot_disabled(&self, slot: &EquipmentSlot) -> bool {
        let disabled_slots = self.disabled_slots.load(Ordering::Relaxed);
        let slot_bit = 1 << slot.get_offset_entity_slot_id(0);

        (disabled_slots & slot_bit) != 0
            || (slot.slot_type() == EquipmentType::Hand && !self.should_show_arms())
    }

    pub fn set_slot_disabled(&self, slot: &EquipmentSlot, disabled: bool) {
        let slot_bit = 1 << slot.get_offset_entity_slot_id(0);
        let current = self.disabled_slots.load(Ordering::Relaxed);

        let new_val = if disabled {
            current | slot_bit
        } else {
            current & !slot_bit
        };

        self.disabled_slots.store(new_val, Ordering::Relaxed);
    }

    pub fn is_invisible(&self) -> bool {
        self.get_entity().invisible.load(Ordering::Relaxed)
    }

    pub fn pack_rotation(&self) -> PackedRotation {
        self.rotation.load()
    }

    pub fn unpack_rotation(&self, packed: &PackedRotation) {
        self.rotation.store(packed.to_owned());
    }

    fn has_item_in_slot(&self, slot: &EquipmentSlot) -> bool {
        !self
            .living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(slot)
            .is_empty()
    }

    /// Vanilla `ArmorStand.getClickedSlot`: which worn item a click at `hit_y` (relative to the
    /// stand's feet) points at. The scale/baby factor of vanilla is not applied.
    fn clicked_slot(&self, hit_y: f64) -> EquipmentSlot {
        let small = self.is_small();
        let y = if small { hit_y * 2.0 } else { hit_y };
        let (feet_len, chest_from, chest_len, legs_len) = if small {
            (0.8, 1.2, 1.0, 1.0)
        } else {
            (0.45, 0.9, 0.7, 0.8)
        };
        if (0.1..0.1 + feet_len).contains(&y) && self.has_item_in_slot(&EquipmentSlot::FEET) {
            EquipmentSlot::FEET
        } else if (chest_from..0.9 + chest_len).contains(&y)
            && self.has_item_in_slot(&EquipmentSlot::CHEST)
        {
            EquipmentSlot::CHEST
        } else if (0.4..0.4 + legs_len).contains(&y) && self.has_item_in_slot(&EquipmentSlot::LEGS)
        {
            EquipmentSlot::LEGS
        } else if y >= 1.6 && self.has_item_in_slot(&EquipmentSlot::HEAD) {
            EquipmentSlot::HEAD
        } else if !self.has_item_in_slot(&EquipmentSlot::MAIN_HAND)
            && self.has_item_in_slot(&EquipmentSlot::OFF_HAND)
        {
            EquipmentSlot::OFF_HAND
        } else {
            EquipmentSlot::MAIN_HAND
        }
    }

    /// Vanilla `ArmorStand.swapItem`: trade the held stack with the worn one (or put one item of
    /// a stack on an empty slot). Returns whether anything changed. Fires
    /// `PlayerArmorStandManipulateEvent` first; a cancel counts as handled with no change.
    fn swap_item(
        &self,
        player: &std::sync::Arc<crate::entity::player::Player>,
        slot: &EquipmentSlot,
        held: &mut ItemStack,
        hand: rocketmc_util::Hand,
    ) -> bool {
        let current = self
            .living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(slot);
        if player.is_creative() && current.is_empty() && !held.is_empty() {
            self.set_stand_slot(slot, held.copy_with_count(1));
            return true;
        }
        if let Some(server) = self.get_entity().world.load().server.upgrade() {
            let mut event = crate::plugin::api::events::player::player_armor_stand_manipulate::PlayerArmorStandManipulateEvent {
                player: player.clone(),
                armor_stand_id: self.get_entity().entity_id,
                slot: slot.get_offset_entity_slot_id(0) as u8,
                cancelled: false,
            };
            server.plugin_manager.fire_blocking(&server, &mut event);
            if event.cancelled {
                return true;
            }
        }
        if !held.is_empty() && held.item_count > 1 {
            if !current.is_empty() {
                return false;
            }
            let one = held.split(1);
            self.set_stand_slot(slot, one);
        } else {
            self.set_stand_slot(slot, held.clone());
            *held = current;
        }
        player.inventory().set_stack_in_hand(hand, held.clone());
        true
    }

    fn set_stand_slot(&self, slot: &EquipmentSlot, stack: ItemStack) {
        self.living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .put(slot, stack.clone());
        self.living_entity
            .send_equipment_changes(&[(slot.clone(), stack)]);
    }

    /// Vanilla `dropEquipment`: every stored item falls out when the armor stand breaks.
    fn drop_equipment(&self) {
        let entity = self.get_entity();
        let stacks: Vec<ItemStack> = {
            let mut equipment = self
                .living_entity
                .entity_equipment
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let stacks = equipment
                .equipment
                .values()
                .filter(|stack| !stack.is_empty())
                .cloned()
                .collect();
            equipment.clear();
            stacks
        };
        let world = entity.world.load();
        let pos = entity.block_pos.load();
        for stack in stacks {
            world.drop_stack(&pos, stack);
        }
    }

    fn break_and_drop_items(&self) {
        let entity = self.get_entity();
        // Vanilla `ArmorStand.brokenByAnything`: the dropped item keeps the armor stand's name.
        let mut armor_stand_item = ItemStack::new(1, &Item::ARMOR_STAND);
        if let Some(name) = entity.custom_name.load().as_ref() {
            armor_stand_item.set_data_component(
                rocketmc_data::data_component_impl::CustomNameImpl { name: name.clone() },
            );
        }
        entity
            .world
            .load()
            .drop_stack(&entity.block_pos.load(), armor_stand_item);

        self.drop_equipment();
        Self::on_break(entity);
    }

    fn on_break(entity: &Entity) {
        let world = entity.world.load();
        world.play_sound(
            Sound::EntityArmorStandBreak,
            SoundCategory::Neutral,
            &entity.pos.load(),
        );
    }

    /// Spawns break particles at the armor stand's position.
    fn spawn_break_particles(entity: &Entity) {
        let world = entity.world.load();
        let pos = entity.pos.load();
        let width = entity.width();
        let height = entity.height();

        // Vanilla `ArmorStand.showBreakingParticles`: ten block-crumb
        // particles of the stand's oak planks, emitted from two thirds up.
        let mut particle_data = Vec::new();
        use rocketmc_protocol::serial::PacketWrite;
        let _ = rocketmc_protocol::codec::var_long::VarLong(i64::from(
            rocketmc_data::Block::OAK_PLANKS.default_state.id.as_u16(),
        ))
        .write(&mut particle_data);
        for player in world.players.load().iter() {
            player.spawn_particle_with_data(
                Vector3::new(pos.x, pos.y + f64::from(height) * 0.6666, pos.z),
                Vector3::new(width / 4.0, height / 4.0, width / 4.0),
                0.05,
                10,
                Particle::Block,
                &particle_data,
            );
        }
    }
}

impl EntityBase for ArmorStandEntity {
    fn can_be_seen_by_anyone(&self) -> bool {
        !self.is_invisible() && !self.is_marker()
    }

    fn write_custom_nbt(&self, nbt: &mut NbtCompound) {
        let disabled_slots = self.disabled_slots.load(Ordering::Relaxed);
        // ...

        nbt.put_bool("Invisible", self.is_invisible());
        nbt.put_bool("Small", self.is_small());
        nbt.put_bool("ShowArms", self.should_show_arms());
        nbt.put_int("DisabledSlots", disabled_slots);
        nbt.put_bool("NoBasePlate", !self.should_show_base_plate());
        if self.is_marker() {
            nbt.put_bool("Marker", true);
        }

        nbt.put("Pose", self.pack_rotation());
    }

    fn read_custom_nbt(&self, nbt: &NbtCompound) {
        let mut flags = 0u8;
        // ...

        if let Some(invisible) = nbt.get_bool("Invisible")
            && invisible
        {
            self.get_entity().set_invisible(invisible);
        }

        if let Some(small) = nbt.get_bool("Small")
            && small
        {
            flags |= ArmorStandFlags::Small as u8;
        }

        if let Some(show_arms) = nbt.get_bool("ShowArms")
            && show_arms
        {
            flags |= ArmorStandFlags::ShowArms as u8;
        }

        if let Some(disabled_slots) = nbt.get_int("DisabledSlots") {
            self.disabled_slots.store(disabled_slots, Ordering::Relaxed);
        }

        if let Some(no_base_plate) = nbt.get_bool("NoBasePlate") {
            if !no_base_plate {
                flags |= ArmorStandFlags::HideBasePlate as u8;
            }
        } else {
            flags |= ArmorStandFlags::HideBasePlate as u8;
        }

        if let Some(marker) = nbt.get_bool("Marker")
            && marker
        {
            flags |= ArmorStandFlags::Marker as u8;
        }

        self.armor_stand_flags.store(flags, Ordering::Relaxed);
        self.update_dimensions();

        if let Some(pose_tag) = nbt.get("Pose") {
            let packed: PackedRotation = pose_tag.clone().into();
            self.unpack_rotation(&packed);
        }
    }

    fn get_entity(&self) -> &Entity {
        &self.living_entity.entity
    }

    fn get_living_entity(&self) -> Option<&LivingEntity> {
        Some(&self.living_entity)
    }

    /// Vanilla `ArmorStand.interactAt`: right-click swaps the worn item for the held one. The
    /// slot comes from the held item's equippable slot, or from the click height when the hand is
    /// empty. Markers and name tags are left alone; spectators get a no-op success.
    fn interact_at(
        &self,
        player: &std::sync::Arc<crate::entity::player::Player>,
        hand: rocketmc_util::Hand,
        hit: Vector3<f64>,
    ) -> Option<bool> {
        let mut held = player.inventory().get_stack_in_hand(hand);
        if self.is_marker() || held.item.id == Item::NAME_TAG.id {
            return None;
        }
        if player.gamemode.load() == rocketmc_util::GameMode::Spectator {
            return Some(true);
        }
        let item_slot = held
            .get_data_component::<rocketmc_data::data_component_impl::EquippableImpl>()
            .map_or(EquipmentSlot::MAIN_HAND, |equippable| {
                equippable.slot.clone()
            });
        if held.is_empty() {
            let clicked = self.clicked_slot(hit.y);
            let target = if self.is_slot_disabled(&clicked) {
                item_slot
            } else {
                clicked
            };
            if self.has_item_in_slot(&target)
                && !self.is_slot_disabled(&target)
                && self.swap_item(player, &target, &mut held, hand)
            {
                return Some(true);
            }
        } else {
            if self.is_slot_disabled(&item_slot) {
                return Some(false);
            }
            if self.swap_item(player, &item_slot, &mut held, hand) {
                return Some(true);
            }
        }
        None
    }

    fn kill(&self, _caller: &dyn EntityBase) {
        let entity = self.get_entity();
        entity.remove();
        entity.world.load().emit_game_event(
            rocketmc_data::game_event::GameEvent::EntityDie.name(),
            entity.pos.load(),
        );
    }

    fn damage_with_context(
        &self,
        _caller: &dyn EntityBase,
        _amount: f32,
        damage_type: DamageType,
        _position: Option<Vector3<f64>>,
        source: Option<&dyn EntityBase>,
        cause: Option<&dyn EntityBase>,
    ) -> bool {
        let entity = self.get_entity();
        if entity.is_removed() {
            return false;
        }

        let world = entity.world.load();

        let mob_griefing_gamerule = {
            let game_rules = &world.level_info.load().game_rules;
            game_rules.mob_griefing
        };

        // Vanilla: only mob attackers are stopped by `mobGriefing`.
        if !mob_griefing_gamerule && cause.is_some_and(|cause| cause.get_mob().is_some()) {
            return false;
        }

        if damage_type.has_tag(&tag::DamageType::MINECRAFT_BYPASSES_INVULNERABILITY) {
            entity.remove();
            return false;
        }

        if entity.is_invulnerable_to(&damage_type, cause) || self.is_invisible() || self.is_marker()
        {
            return false;
        }

        if damage_type.has_tag(&tag::DamageType::MINECRAFT_IS_EXPLOSION) {
            self.drop_equipment();
            Self::on_break(entity);
            entity.remove();
            return false;
        }

        // Vanilla `ArmorStand.hurtServer`: fire sources ignite armor stands and burning wears them
        // down instead of breaking them outright.
        if damage_type.has_tag(&tag::DamageType::MINECRAFT_IGNITES_ARMOR_STANDS) {
            if entity.is_on_fire() {
                self.cause_damage(entity, 0.15);
            } else {
                self.set_on_fire_for(5.0);
            }
            return false;
        }

        if damage_type.has_tag(&tag::DamageType::MINECRAFT_BURNS_ARMOR_STANDS)
            && self.living_entity.health.load() > 0.5
        {
            self.cause_damage(entity, 4.0);
            return false;
        }

        let can_break = damage_type.has_tag(&tag::DamageType::MINECRAFT_CAN_BREAK_ARMOR_STAND);
        let always_kills =
            damage_type.has_tag(&tag::DamageType::MINECRAFT_ALWAYS_KILLS_ARMOR_STANDS);

        if !can_break && !always_kills {
            return false;
        }

        let attacker = cause.or(source);
        if let Some(attacker) = attacker
            && let Some(player) = attacker.get_player()
        {
            if !player
                .abilities
                .try_lock()
                .is_ok_and(|a| a.allow_modify_world)
            {
                return false;
            } else if player.is_creative() {
                Self::spawn_break_particles(entity);
                entity.remove();
                return true;
            }
        }

        let time = world
            .level_time
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .query_gametime();

        if time - self.last_hit_time.load(Ordering::Relaxed) > 5 && !always_kills {
            // Vanilla only broadcasts entity event 32; the Java client plays
            // the ARMOR_STAND_HIT sound itself from `handleEntityEvent`, so no
            // server-side sound here (it would play twice).
            world.send_entity_status(entity, EntityStatus::ArmorstandWobble, ActorEventID::None);
            // Vanilla emits ENTITY_DAMAGE so sculk sensors hear the hit
            // (context = the attacker).
            if let Some(attacker) = attacker {
                world.emit_game_event_with_context(
                    rocketmc_data::game_event::GameEvent::EntityDamage.name(),
                    entity.pos.load(),
                    &crate::world::game_event::GameEventContext {
                        source_entity: Some(attacker),
                    },
                );
            }
            self.last_hit_time.store(time, Ordering::Relaxed);
        } else {
            Self::spawn_break_particles(entity);
            world.play_sound(
                Sound::EntityArmorStandBreak,
                SoundCategory::Neutral,
                &entity.block_pos.load().to_f64(),
            );
            self.break_and_drop_items();
            entity.remove();
        }

        true
    }

    fn get_gravity(&self) -> f64 {
        0.08
    }

    fn cast_any(&self) -> &dyn std::any::Any {
        self
    }
}

pub enum ArmorStandFlags {
    /// Small armor stand Flag
    Small = 1,
    /// Show arms Flag
    ShowArms = 4,
    /// Hide base plate fLag
    HideBasePlate = 8,
    /// Marker Flag
    Marker = 16,
}
