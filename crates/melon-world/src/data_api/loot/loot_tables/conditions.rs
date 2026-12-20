//! Loot conditions and number providers in the plain case: what chance
//! they leave and which [`Note`]s they add.

use std::ops::{BitOr, BitOrAssign};

use miraculix::cast::Cast;
use pumpkin_data::loot_table::{LootCondition, LootNumberProvider, LootPredicateValue};

use super::Note;

/// What a drop depends on, shown as notes.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Needs(u8);

impl Needs {
    pub(super) const NONE: Self = Self(0);
    pub(super) const PLAYER_KILL: Self = Self(1);
    pub(super) const SILK_TOUCH: Self = Self(1 << 1);
    pub(super) const SHEARS: Self = Self(1 << 2);
    pub(super) const LOOTING: Self = Self(1 << 3);
    pub(super) const FORTUNE: Self = Self(1 << 4);
    pub(super) const SMELTS_ON_FIRE: Self = Self(1 << 5);
    pub(super) const TOOL: Self = Self(1 << 6);
    pub(super) const CONDITIONAL: Self = Self(1 << 7);

    const NOTES: [(Self, Note); 8] = [
        (Self::PLAYER_KILL, Note::PlayerKill),
        (Self::SILK_TOUCH, Note::SilkTouch),
        (Self::SHEARS, Note::Shears),
        (Self::LOOTING, Note::Looting),
        (Self::FORTUNE, Note::Fortune),
        (Self::SMELTS_ON_FIRE, Note::SmeltsOnFire),
        (Self::TOOL, Note::Tool),
        (Self::CONDITIONAL, Note::Conditional),
    ];

    const fn has(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub(super) fn notes(self) -> Vec<Note> {
        Self::NOTES
            .iter()
            .filter(|(needs, _)| self.has(*needs))
            .map(|(_, note)| *note)
            .collect()
    }

    /// The note for an enchantment that changes a chance or count.
    pub(super) fn enchantment(name: Option<&str>) -> Self {
        match name {
            Some(n) if n.ends_with("looting") => Self::LOOTING,
            Some(n) if n.ends_with("fortune") => Self::FORTUNE,
            _ => Self::TOOL,
        }
    }

    /// The note for a `match_tool` predicate.
    fn tool(predicate: &LootPredicateValue) -> Self {
        if mentions(predicate, "silk_touch") {
            Self::SILK_TOUCH
        } else if mentions(predicate, "shears") {
            Self::SHEARS
        } else {
            Self::TOOL
        }
    }
}

impl BitOr for Needs {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for Needs {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

/// Whether any key or string in `value` contains `needle`.
fn mentions(value: &LootPredicateValue, needle: &str) -> bool {
    match value {
        LootPredicateValue::String(s) => s.contains(needle),
        LootPredicateValue::Array(values) => values.iter().any(|v| mentions(v, needle)),
        LootPredicateValue::Object(map) => map
            .iter()
            .any(|(k, v)| k.contains(needle) || mentions(v, needle)),
        _ => false,
    }
}

/// A condition in the plain case: its chance, its note, and whether it
/// picks a case (a tool, a mob's state) rather than rolling a chance.
#[derive(Clone, Copy)]
pub(super) struct Check {
    pub(super) chance: f64,
    pub(super) needs: Needs,
    pub(super) case: bool,
}

impl Check {
    const PASS: Self = Self {
        chance: 1.0,
        needs: Needs::NONE,
        case: false,
    };

    const fn case(needs: Needs) -> Self {
        Self {
            chance: 1.0,
            needs,
            case: true,
        }
    }

    const fn chance(chance: f64, needs: Needs) -> Self {
        Self {
            chance,
            needs,
            case: false,
        }
    }

    /// `LootItemCondition.test`, without a world to test against.
    pub(super) fn of(condition: &LootCondition) -> Self {
        match condition {
            LootCondition::None
            | LootCondition::SurvivesExplosion
            | LootCondition::NoSilkTouch
            | LootCondition::NoSilkTouchOrShears
            | LootCondition::MatchBlock(_) => Self::PASS,
            LootCondition::Never => Self::chance(0.0, Needs::NONE),
            LootCondition::SilkTouch => Self::case(Needs::SILK_TOUCH),
            LootCondition::Shears => Self::case(Needs::SHEARS),
            LootCondition::SilkTouchOrShears => Self::case(Needs::SILK_TOUCH | Needs::SHEARS),
            LootCondition::KilledByPlayer => Self::chance(1.0, Needs::PLAYER_KILL),
            LootCondition::RandomChance { chance } => Self::chance(f64::from(*chance), Needs::NONE),
            LootCondition::RandomChanceWithEnchantmentLevel { base, .. } => {
                Self::chance(f64::from(*base), Needs::TOOL)
            }
            LootCondition::RandomChanceWithEnchantedBonus {
                enchantment,
                unenchanted_chance,
                ..
            } => Self::chance(
                f64::from(*unenchanted_chance),
                Needs::enchantment(Some(enchantment)),
            ),
            LootCondition::RandomChanceWithLooting { chance, .. } => {
                Self::chance(f64::from(*chance), Needs::LOOTING)
            }
            LootCondition::TableBonus {
                enchantment,
                chances,
            } => Self::chance(
                chances.first().copied().map_or(1.0, f64::from),
                Needs::enchantment(Some(enchantment)),
            ),
            LootCondition::AllOf(all) => all.iter().map(Self::of).fold(Self::PASS, |a, b| Self {
                chance: a.chance * b.chance,
                needs: a.needs | b.needs,
                case: a.case || b.case,
            }),
            LootCondition::AnyOf(any) => {
                let checks: Vec<Self> = any.iter().map(Self::of).collect();
                Self {
                    chance: 1.0 - checks.iter().map(|c| 1.0 - c.chance).product::<f64>(),
                    needs: checks.iter().fold(Needs::NONE, |n, c| n | c.needs),
                    case: checks.iter().any(|c| c.case),
                }
            }
            LootCondition::Inverted(inner) => {
                let inner = Self::of(inner);
                if inner.case {
                    Self::PASS
                } else {
                    Self::chance(1.0 - inner.chance, Needs::NONE)
                }
            }
            LootCondition::EntityOnFire | LootCondition::DirectAttackerWeaponEnchantment(_) => {
                Self::case(Needs::SMELTS_ON_FIRE)
            }
            LootCondition::MatchTool(predicate) => Self::case(Needs::tool(predicate)),
            LootCondition::Reference(name) if name.contains("silk_touch") => {
                Self::case(Needs::SILK_TOUCH)
            }
            LootCondition::Reference(name) if name.contains("shear") => Self::case(Needs::SHEARS),
            LootCondition::Reference(_)
            | LootCondition::EntityProperties { .. }
            | LootCondition::LocationCheck { .. }
            | LootCondition::WeatherCheck { .. }
            | LootCondition::EnchantmentActiveCheck { .. }
            | LootCondition::DamageSourceTag { .. }
            | LootCondition::DamageSourceProperties(_)
            | LootCondition::TimeCheck { .. }
            | LootCondition::ValueCheck { .. } => Self::case(Needs::CONDITIONAL),
        }
    }
}

/// `NumberProvider`'s range: constant, uniform, binomial `0..=n`.
pub(super) fn range(number: &LootNumberProvider) -> (f64, f64) {
    match *number {
        LootNumberProvider::Constant(v) => (v, v),
        LootNumberProvider::Uniform { min, max } => (min, max),
        LootNumberProvider::Binomial { n, .. } => (0.0, f64::from(n)),
    }
}

/// The chance something with `chance` per roll comes up at least once in
/// a roll count spread evenly over `rolls`.
pub(super) fn at_least_once(chance: f64, rolls: (f64, f64)) -> f64 {
    let lo = rolls.0.round().max(0.0).saturating_as::<i32>();
    let hi = rolls.1.round().saturating_as::<i32>().max(lo);
    let sum: f64 = (lo..=hi).map(|k| 1.0 - (1.0 - chance).powi(k)).sum();
    sum / f64::from(hi - lo + 1)
}
