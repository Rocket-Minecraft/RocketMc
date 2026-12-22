use crate::world::World;
use rocketmc_macros::{Event, cancellable};
use std::sync::Arc;

/// Which part of a world border a [`WorldBorderChangeEvent`] changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldBorderChangeType {
    /// The border centre moves.
    Center,
    /// The border diameter changes, instantly or over time.
    Size,
    /// The warning distance changes.
    WarningDistance,
    /// The warning time changes.
    WarningTime,
    /// The damage buffer changes.
    DamageBuffer,
    /// The damage per block changes.
    DamageAmount,
    /// The whole border is reset to its defaults.
    Reset,
}

/// The settings of a world border.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldBorderSettings {
    /// X coordinate of the border centre.
    pub center_x: f64,
    /// Z coordinate of the border centre.
    pub center_z: f64,
    /// Target diameter of the border in blocks.
    pub diameter: f64,
    /// Distance from the border, in blocks, at which the warning shows.
    pub warning_distance: i32,
    /// Time, in ticks, a shrinking border has to be away before the warning shows.
    pub warning_time: i32,
    /// Distance, in blocks, outside the border before damage starts.
    pub damage_buffer: f32,
    /// Damage per second dealt for each block outside the damage buffer.
    pub damage_amount: f32,
}

impl WorldBorderSettings {
    /// The vanilla defaults a border is reset to.
    pub const DEFAULT: Self = Self {
        center_x: 0.0,
        center_z: 0.0,
        diameter: 29_999_984.0,
        warning_distance: 5,
        warning_time: 15,
        damage_buffer: 5.0,
        damage_amount: 0.2,
    };
}

/// An event that occurs when a world border is changed (command, plugin, ...).
///
/// Only the settings that belong to [`change_type`](Self::change_type) are
/// applied: the centre for `Center`, the diameter and `lerp_millis` for `Size`,
/// the matching single field for the warning and damage types, and every
/// setting for `Reset`. A handler may edit those fields in `new_settings`, and
/// the edited values are applied. Cancelling the event leaves the border as it
/// is. No lock on the border is held while handlers run.
#[cancellable]
#[derive(Event, Clone)]
pub struct WorldBorderChangeEvent {
    /// The world whose border is changing.
    pub world: Arc<World>,

    /// Which part of the border changes.
    pub change_type: WorldBorderChangeType,

    /// The border settings before the change.
    pub old_settings: WorldBorderSettings,

    /// The border settings after the change.
    pub new_settings: WorldBorderSettings,

    /// For `Size` changes, how long the resize takes in milliseconds.
    /// `None` resizes the border instantly.
    pub lerp_millis: Option<i64>,
}
