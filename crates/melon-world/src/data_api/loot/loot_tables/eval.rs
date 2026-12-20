//! `LootTable.getRandomItems` as every drop it can give, with chances and
//! amounts in the plain case.

use miraculix::cast::Cast;
use pumpkin_data::item::Item;
use pumpkin_data::item_stack::ItemStack;
use pumpkin_data::loot_table::{
    LootBonusFormula, LootEntry, LootEntryKind, LootFunction, LootFunctionKind, LootPool,
    LootTable, get_loot_table,
};
use pumpkin_data::tag::{RegistryKey, get_tag_ids};

use super::Drop;
use super::conditions::{Check, Needs, at_least_once, range};

/// How deep `minecraft:loot_table` entries are followed.
const MAX_DEPTH: u8 = 8;

/// One possible drop, while the table is walked.
#[derive(Clone)]
struct Candidate {
    item: &'static Item,
    chance: f64,
    amount: (f64, f64),
    needs: Needs,
}

impl Candidate {
    /// `LootItemFunction.apply`, as the range of counts it can give.
    fn apply(&mut self, function: &LootFunction) {
        let check = Check::of(&function.condition);
        let before = self.amount;
        match &function.kind {
            LootFunctionKind::SetCount { count, add } => {
                let (lo, hi) = range(count);
                self.amount = if *add {
                    (before.0 + lo, before.1 + hi)
                } else {
                    (lo, hi)
                };
            }
            LootFunctionKind::EnchantedCountIncrease { .. } => {
                self.needs |= Needs::enchantment(function.enchantment);
            }
            LootFunctionKind::LimitCount { min, max } => {
                if let Some(min) = min {
                    let lo = range(min).0;
                    self.amount = (self.amount.0.max(lo), self.amount.1.max(lo));
                }
                if let Some(max) = max {
                    let hi = range(max).1;
                    self.amount = (self.amount.0.min(hi), self.amount.1.min(hi));
                }
            }
            LootFunctionKind::ApplyBonus(formula) => {
                self.needs |= Needs::enchantment(function.enchantment);
                // `ApplyBonusCount.BinomialWithBonusCount`: `extra` tries at level 0.
                if let LootBonusFormula::BinomialWithBonusCount { extra, .. } = formula {
                    self.amount.1 += f64::from(*extra);
                }
            }
            LootFunctionKind::FurnaceSmelt => self.needs |= Needs::SMELTS_ON_FIRE,
            LootFunctionKind::EnchantRandomly { .. }
            | LootFunctionKind::EnchantWithLevels { .. }
            | LootFunctionKind::SetEnchantments { .. } => {
                if self.item.id == Item::BOOK.id {
                    self.item = &Item::ENCHANTED_BOOK;
                }
            }
            LootFunctionKind::ExplosionDecay
            | LootFunctionKind::SetStewEffect(_)
            | LootFunctionKind::ExplorationMap { .. }
            | LootFunctionKind::DiscardWithoutMapId
            | LootFunctionKind::SetPotion(_)
            | LootFunctionKind::SetDamage { .. }
            | LootFunctionKind::SetOminousBottleAmplifier(_)
            | LootFunctionKind::SetInstrument(_)
            | LootFunctionKind::SetName { .. }
            | LootFunctionKind::CopyState { .. } => {}
        }
        if check.case || check.chance < 1.0 {
            self.amount = (before.0.min(self.amount.0), before.1.max(self.amount.1));
            self.needs |= check.needs;
        }
    }

    /// As the API shows it; a constant amount is also the stack's count.
    fn to_drop(&self) -> Drop {
        let (lo, hi) = (self.amount.0.max(0.0), self.amount.1.max(0.0));
        let constant = (hi - lo).abs() < 1e-9 && lo >= 1.0;
        let count = if constant {
            lo.round().saturating_as::<u8>().max(1)
        } else {
            1
        };
        Drop {
            stack: ItemStack::new(count, self.item),
            chance: if self.chance < 0.9999 {
                self.chance.nearest_as::<f32>()
            } else {
                1.0
            },
            min: lo.nearest_as::<f32>(),
            max: hi.nearest_as::<f32>(),
            notes: self.needs.notes(),
        }
    }
}

/// Where in a table an entry sits: the chance and notes so far, and the
/// functions around it, outermost first.
#[derive(Clone)]
struct Path {
    chance: f64,
    needs: Needs,
    functions: Vec<&'static [LootFunction]>,
}

impl Path {
    fn inside(&self, chance: f64, needs: Needs, functions: &'static [LootFunction]) -> Self {
        let mut path = self.clone();
        path.chance *= chance;
        path.needs |= needs;
        if !functions.is_empty() {
            path.functions.push(functions);
        }
        path
    }

    /// A drop of `item` here, its functions applied innermost first.
    fn drop(&self, item: &'static Item, chance: f64) -> Candidate {
        let mut drop = Candidate {
            item,
            chance: self.chance * chance,
            amount: (1.0, 1.0),
            needs: self.needs,
        };
        for function in self.functions.iter().rev().flat_map(|f| f.iter()) {
            drop.apply(function);
        }
        drop
    }
}

/// Merges drops of the same item and notes; `exclusive` ones (one roll's
/// outcomes) add their chances, others combine as independent.
fn merge(drops: &mut Vec<Candidate>, exclusive: bool) {
    let mut merged: Vec<Candidate> = Vec::with_capacity(drops.len());
    for drop in drops.drain(..) {
        match merged
            .iter_mut()
            .find(|m| m.item.id == drop.item.id && m.needs == drop.needs)
        {
            Some(m) => {
                m.chance = if exclusive {
                    (m.chance + drop.chance).min(1.0)
                } else {
                    1.0 - (1.0 - m.chance) * (1.0 - drop.chance)
                };
                m.amount = (m.amount.0.min(drop.amount.0), m.amount.1.max(drop.amount.1));
            }
            None => merged.push(drop),
        }
    }
    *drops = merged;
}

/// `LootTable.getRandomItems` as every drop it can give.
fn table(table: &LootTable, path: &Path, depth: u8, out: &mut Vec<Candidate>) {
    let path = path.inside(1.0, Needs::NONE, table.functions);
    for pool in table.pools {
        self::pool(pool, &path, depth, out);
    }
}

/// `LootPool.addRandomItems`: one weighted pick per roll.
fn pool(pool: &LootPool, path: &Path, depth: u8, out: &mut Vec<Candidate>) {
    let check = Check::of(&pool.condition);
    if check.chance <= 0.0 {
        return;
    }
    let roll = Path {
        chance: 1.0,
        needs: path.needs | check.needs,
        functions: path.functions.clone(),
    }
    .inside(1.0, Needs::NONE, pool.functions);
    let total: f64 = pool
        .entries
        .iter()
        .map(|e| f64::from(e.weight.max(1)))
        .sum();
    let mut rolled = Vec::new();
    for e in pool.entries {
        let share = f64::from(e.weight.max(1)) / total;
        entry(e, &roll.inside(share, Needs::NONE, &[]), depth, &mut rolled);
    }
    merge(&mut rolled, true);
    let rolls = range(&pool.rolls);
    for mut drop in rolled {
        drop.chance = at_least_once(drop.chance, rolls) * check.chance * path.chance;
        out.push(drop);
    }
}

/// `LootPoolEntryContainer.expand`, as every leaf it can give.
fn entry(entry: &LootEntry, path: &Path, depth: u8, out: &mut Vec<Candidate>) {
    let check = Check::of(&entry.condition);
    if check.chance <= 0.0 {
        return;
    }
    let path = path.inside(check.chance, check.needs, entry.functions);
    match entry.kind {
        LootEntryKind::Item(name) => {
            out.extend(Item::from_registry_key(name).map(|i| path.drop(i, 1.0)));
        }
        LootEntryKind::Tag { name, expand } => {
            let items: Vec<&'static Item> =
                get_tag_ids(RegistryKey::Item, name.strip_prefix('#').unwrap_or(name))
                    .into_iter()
                    .flatten()
                    .filter_map(|&id| Item::from_id(id))
                    .collect();
            let each = if expand {
                1.0 / items.len().max(1).nearest_as::<f64>()
            } else {
                1.0
            };
            out.extend(items.into_iter().map(|i| path.drop(i, each)));
        }
        // `AlternativesEntry`: the first child whose condition passes.
        LootEntryKind::Alternatives(children) => {
            let mut left = 1.0;
            for child in children {
                self::entry(child, &path.inside(left, Needs::NONE, &[]), depth, out);
                let check = Check::of(&child.condition);
                if !check.case {
                    left *= 1.0 - check.chance;
                    if left <= 0.0 {
                        break;
                    }
                }
            }
        }
        LootEntryKind::Group(children) | LootEntryKind::Sequence(children) => {
            for child in children {
                self::entry(child, &path, depth, out);
            }
        }
        LootEntryKind::Table(key) if depth < MAX_DEPTH => {
            if let Some(t) = get_loot_table(key.strip_prefix("minecraft:").unwrap_or(key)) {
                table(t, &path, depth + 1, out);
            }
        }
        LootEntryKind::InlineTable(t) if depth < MAX_DEPTH => table(t, &path, depth + 1, out),
        LootEntryKind::Table(_)
        | LootEntryKind::InlineTable(_)
        | LootEntryKind::Dynamic(_)
        | LootEntryKind::Empty => {}
    }
}

/// Every drop of the table at `key` (`blocks/stone`), merged.
pub(super) fn drops(key: &str) -> Vec<Drop> {
    let Some(loot) = get_loot_table(key) else {
        return Vec::new();
    };
    let root = Path {
        chance: 1.0,
        needs: Needs::NONE,
        functions: Vec::new(),
    };
    let mut out = Vec::new();
    table(loot, &root, 0, &mut out);
    merge(&mut out, false);
    out.iter()
        .filter(|d| d.chance > 0.0 && d.amount.1 > 0.0)
        .map(Candidate::to_drop)
        .collect()
}
