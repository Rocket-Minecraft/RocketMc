use std::sync::RwLock;

use rocketmc_inventory::crafting::recipe_provider::RecipeProvider;
pub use rocketmc_protocol::codec::recipe::DynamicRecipe;
use rocketmc_protocol::codec::recipe::OwnedCraftingRecipe;

pub struct RecipeManager {
    dynamic_recipes: RwLock<Vec<DynamicRecipe>>,
}

impl Default for RecipeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl RecipeManager {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            dynamic_recipes: RwLock::new(Vec::new()),
        }
    }

    pub fn add_recipe(&self, recipe: DynamicRecipe) {
        let mut recipes = self
            .dynamic_recipes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        recipes.push(recipe);
    }

    pub fn add_recipes(&self, new_recipes: impl IntoIterator<Item = DynamicRecipe>) {
        let mut recipes = self
            .dynamic_recipes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        recipes.extend(new_recipes);
    }

    pub fn set_recipes(&self, new_recipes: Vec<DynamicRecipe>) {
        let mut recipes = self
            .dynamic_recipes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *recipes = new_recipes;
    }

    pub fn clear(&self) {
        let mut recipes = self
            .dynamic_recipes
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        recipes.clear();
    }

    pub fn get_dynamic_recipes_internal(&self) -> Vec<DynamicRecipe> {
        self.dynamic_recipes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Vanilla `RecipeManager.getLearnableRecipes`, used by `/recipe ... *`:
    /// every recipe except the special ones (`Recipe.isSpecial`).
    pub fn get_learnable_recipes(&self) -> Vec<DynamicRecipe> {
        self.get_dynamic_recipes_internal()
            .into_iter()
            .filter(|recipe| !matches!(recipe, DynamicRecipe::SpecialCrafting(_)))
            .collect()
    }

    /// Vanilla `ResourceKeyArgument.getRecipe`: resolves a recipe identifier
    /// to the id the recipe book addresses it by, or `None` when the recipe is
    /// unknown or not learnable (special).
    pub fn find_learnable_recipe(&self, id: &str) -> Option<String> {
        let bare = id.strip_prefix("minecraft:").unwrap_or(id);
        self.get_learnable_recipes().iter().find_map(|recipe| {
            let recipe_id = recipe_book_id(recipe);
            (recipe_id == id || recipe_id.strip_prefix("minecraft:").unwrap_or(&recipe_id) == bare)
                .then_some(recipe_id)
        })
    }
}

/// The identifier a recipe is addressed by in the recipe book, vanilla
/// `RecipeHolder.id()`; crafting recipes fall back to their result item.
pub fn recipe_book_id(recipe: &DynamicRecipe) -> String {
    recipe.recipe_id().map_or_else(
        || match recipe {
            DynamicRecipe::Crafting(
                OwnedCraftingRecipe::Shaped { result, .. }
                | OwnedCraftingRecipe::Shapeless { result, .. },
            ) => result.item_id.clone(),
            _ => String::new(),
        },
        ToString::to_string,
    )
}

impl RecipeProvider for RecipeManager {
    fn get_dynamic_recipes(&self) -> Vec<DynamicRecipe> {
        self.dynamic_recipes
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}
