#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CrackinessLevel {
    None,
    Low,
    Medium,
    High,
}

pub struct Crackiness {
    low: f32,
    medium: f32,
    high: f32,
}

impl Crackiness {
    pub const GOLEM: Self = Self::new(0.75, 0.5, 0.25);
    /// Vanilla `Crackiness.WOLF_ARMOR`.
    pub const WOLF_ARMOR: Self = Self::new(0.95, 0.69, 0.32);

    const fn new(low: f32, medium: f32, high: f32) -> Self {
        Self { low, medium, high }
    }

    #[must_use]
    pub fn by_fraction(&self, fraction: f32) -> CrackinessLevel {
        if fraction < self.high {
            CrackinessLevel::High
        } else if fraction < self.medium {
            CrackinessLevel::Medium
        } else if fraction < self.low {
            CrackinessLevel::Low
        } else {
            CrackinessLevel::None
        }
    }

    /// Vanilla `Crackiness.byDamage`: the level for a damage value out of a
    /// max damage.
    #[must_use]
    #[expect(clippy::cast_precision_loss)]
    pub fn by_damage(&self, damage: i32, max_damage: i32) -> CrackinessLevel {
        self.by_fraction((max_damage - damage) as f32 / max_damage as f32)
    }
}
