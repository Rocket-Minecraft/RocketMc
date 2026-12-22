//! Window property definitions.
//!
//! This module defines container-specific UI properties that need to be synchronized
//! between server and client. These include progress bars, fuel indicators, and
//! other visual elements in container screens.
//!
//! # Window Properties
//!
//! Properties are identified by a unique ID and sent to the client to update
//! the container's visual state:
//! - Furnace: Fire icon animation, smelting progress
//! - Enchantment table: Level requirements, available enchantments
//! - Brewing stand: Brew time, fuel level
//! - Anvil: Repair cost
//!
//! See the Minecraft wiki for property ID mappings.

/// Trait for types that can be converted to window property IDs.
pub trait WindowPropertyTrait {
    /// Converts this property to its protocol ID.
    fn to_id(self) -> i16;
}

/// A window property with a specific value.
///
/// Used to send property updates to the client (e.g., furnace progress bar).
pub struct WindowProperty<T: WindowPropertyTrait> {
    /// The property type being tracked (e.g., furnace fire icon, progress arrow).
    window_property: T,
    /// The current value of the property.
    value: i16,
}

impl<T: WindowPropertyTrait> WindowProperty<T> {
    /// Creates a new window property.
    ///
    /// # Arguments
    /// - `window_property` - The property type
    /// - `value` - The property value
    #[must_use]
    pub const fn new(window_property: T, value: i16) -> Self {
        Self {
            window_property,
            value,
        }
    }

    /// Converts this property to a tuple of (id, value).
    #[must_use]
    pub fn into_tuple(self) -> (i16, i16) {
        (self.window_property.to_id(), self.value)
    }
}

/// Furnace window properties.
pub enum Furnace {
    /// Fire icon animation level (0-250).
    FireIcon,
    /// Maximum fuel burn time.
    MaximumFuelBurnTime,
    /// Arrow progress animation (0-250).
    ProgressArrow,
    /// Maximum smelting progress time.
    MaximumProgress,
}

/// Enchantment table window properties.
pub enum EnchantmentTable {
    /// Experience level requirement for a specific slot.
    LevelRequirement { slot: u8 },
    /// Random seed for enchantment generation.
    EnchantmentSeed,
    /// Enchantment ID for a specific slot.
    EnchantmentId { slot: u8 },
    /// Enchantment level for a specific slot.
    EnchantmentLevel { slot: u8 },
}

// TODO: No more magic numbers
impl WindowPropertyTrait for EnchantmentTable {
    fn to_id(self) -> i16 {
        use EnchantmentTable::{
            EnchantmentId, EnchantmentLevel, EnchantmentSeed, LevelRequirement,
        };

        i16::from(match self {
            LevelRequirement { slot } => slot,
            EnchantmentSeed => 3,
            EnchantmentId { slot } => 4 + slot,
            EnchantmentLevel { slot } => 7 + slot,
        })
    }
}

/// Beacon window properties.
pub enum Beacon {
    /// Effect power level (1-4).
    PowerLevel,
    /// First selected potion effect ID.
    FirstPotionEffect,
    /// Second selected potion effect ID.
    SecondPotionEffect,
}

/// Vanilla `BeaconMenu`: property 0 is the beacon level, 1 the primary
/// effect and 2 the secondary effect (encoded via `encodeEffect`).
impl WindowPropertyTrait for Beacon {
    fn to_id(self) -> i16 {
        match self {
            Self::PowerLevel => 0,
            Self::FirstPotionEffect => 1,
            Self::SecondPotionEffect => 2,
        }
    }
}

/// Anvil window properties.
pub enum Anvil {
    /// Total repair cost in experience levels.
    RepairCost,
}

impl WindowPropertyTrait for Anvil {
    fn to_id(self) -> i16 {
        match self {
            Self::RepairCost => 0,
        }
    }
}

/// Brewing stand window properties.
pub enum BrewingStand {
    /// Brewing progress (0-400).
    BrewTime,
    /// Fuel time remaining (0-20).
    FuelTime,
}

/// Stonecutter window properties.
pub enum Stonecutter {
    /// ID of the selected recipe.
    SelectedRecipe,
}

/// Loom window properties.
pub enum Loom {
    /// ID of the selected pattern.
    SelectedPattern,
}

/// Lectern window properties.
pub enum Lectern {
    /// Current page number being viewed.
    PageNumber,
}

pub trait PropertyDelegate: Sync + Send {
    fn get_property(&self, index: i32) -> i32;
    fn set_property(&self, index: i32, value: i32);
    fn get_properties_size(&self) -> i32;
}

/// Trait for extracting smelting experience from cooking block entities.
pub trait ExperienceContainer: Send + Sync {
    /// Extract and reset accumulated experience, returning the total as an integer
    fn extract_experience(&self) -> i32;
    /// Extract and reset accumulated experience, returning one entry per used
    /// recipe. Vanilla `awardUsedRecipesAndPopExperience` pops a separate
    /// `ExperienceOrb.award` for each recipe.
    fn extract_experience_amounts(&self) -> Vec<i32>;
    /// The vanilla recipe ids used since the last extraction (vanilla
    /// `AbstractFurnaceBlockEntity.awardUsedRecipes` → `ServerPlayer.awardRecipes`).
    fn extract_used_recipe_ids(&self) -> Vec<String> {
        Vec::new()
    }
}
