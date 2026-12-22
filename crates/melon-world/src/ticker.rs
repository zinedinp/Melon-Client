//! The block entities whose client ticker runs though nothing is drawn
//! ([`crate::block_entity::TICKER_STATES`]), and what of their data it reads.

use pumpkin_data::{Block, BlockId, BlockStateId};
use pumpkin_nbt::tag::NbtTag;

/// A block entity with a client ticker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticker {
    pub pos: [i32; 3],
    /// The game time it was made at (`PotentSulfurBlockEntity.setLevel`'s `eruptionTick`).
    pub since: i64,
    /// `VaultSharedData.hasDisplayItem`.
    pub display_item: bool,
}

/// The block of `state`, if it exists.
fn block_of(state: u16) -> Option<BlockId> {
    BlockStateId::new(state).map(BlockStateId::to_block_id)
}

/// Whether `state` is a vault.
#[must_use]
pub fn is_vault(state: u16) -> bool {
    block_of(state) == Some(Block::VAULT.id)
}

/// Whether `state` is potent sulfur.
#[must_use]
pub fn is_potent_sulfur(state: u16) -> bool {
    block_of(state) == Some(Block::POTENT_SULFUR.id)
}

/// `VaultBlockEntity.loadAdditional`'s `shared_data`: whether its
/// `display_item` is a stack (`hasDisplayItem`); `None` without `shared_data`,
/// which leaves the vault's as it was.
#[must_use]
pub fn vault_display_item(tag: &NbtTag) -> Option<bool> {
    let NbtTag::Compound(tag) = tag else {
        return None;
    };
    let shared = tag.get_compound("shared_data")?;
    // `ItemStack.lenientOptionalFieldOf`: what doesn't parse is empty.
    let shown = shared.get_compound("display_item").is_some_and(|item| {
        let id = item.get_string("id").unwrap_or("air");
        let real = !matches!(id, "air" | "minecraft:air");
        real && item.get_int("count").is_none_or(|count| count > 0)
    });
    Some(shown)
}

/// `PotentSulfurBlockEntity.isGeyserPassableBlock` with a
/// `CollisionContext.positionContext` below the block: air, water, or no
/// collision. A scaffold is above the context, so it has none either.
fn geyser_passable(state: u16) -> bool {
    let Some(id) = BlockStateId::new(state) else {
        return false;
    };
    let block = id.to_block_id();
    let state = id.to_state();
    state.is_air()
        || block == Block::WATER.id
        || block == Block::SCAFFOLDING.id
        || state.collision_shapes.is_empty()
}

/// `FluidState.isSourceOfType(WATER)`.
fn water_source(state: u16) -> bool {
    crate::fluid::fluid_of(state)
        .is_some_and(|f| f.kind == crate::fluid::FluidKind::Water && f.is_source())
}

/// `PotentSulfurBlockEntity.findNoxiousGasSourceBlock`: up through the
/// water sources above `pos`, the first passable block within five; `None`
/// when something solid is in the way. `block_at` is the level's block state.
#[must_use]
pub fn noxious_gas_source(block_at: impl Fn([i32; 3]) -> u16, pos: [i32; 3]) -> Option<[i32; 3]> {
    let [x, y, z] = pos;
    for y in y + 1..=y + 5 {
        let state = block_at([x, y, z]);
        let through = water_source(state)
            && (block_of(state) == Some(Block::WATER.id) || geyser_passable(state));
        if through {
            continue;
        }
        return geyser_passable(state).then_some([x, y, z]);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_nbt::compound::NbtCompound;

    fn compound(entries: Vec<(&str, NbtTag)>) -> NbtCompound {
        let mut c = NbtCompound::new();
        for (k, v) in entries {
            c.put(k, v);
        }
        c
    }

    #[test]
    fn a_vault_shows_an_item_only_when_its_shared_data_names_one() {
        let item = compound(vec![
            ("id", NbtTag::String("minecraft:diamond".into())),
            ("count", NbtTag::Int(1)),
        ]);
        let with = |shared: NbtCompound| {
            NbtTag::Compound(compound(vec![("shared_data", NbtTag::Compound(shared))]))
        };
        let shown = with(compound(vec![("display_item", NbtTag::Compound(item))]));
        assert_eq!(vault_display_item(&shown), Some(true));
        assert_eq!(vault_display_item(&with(NbtCompound::new())), Some(false));
        let air = compound(vec![("id", NbtTag::String("minecraft:air".into()))]);
        let air = with(compound(vec![("display_item", NbtTag::Compound(air))]));
        assert_eq!(vault_display_item(&air), Some(false));
        assert_eq!(
            vault_display_item(&NbtTag::Compound(NbtCompound::new())),
            None
        );
    }

    #[test]
    fn the_gas_rises_through_water_sources_to_the_first_open_block() {
        let water = Block::WATER.default_state.id.as_u16();
        let stone = Block::STONE.default_state.id.as_u16();
        let flowing = Block::WATER.states[3].id.as_u16();
        let column = |cells: Vec<u16>| {
            move |[_, y, _]: [i32; 3]| {
                usize::try_from(y - 1)
                    .ok()
                    .and_then(|i| cells.get(i).copied())
                    .unwrap_or(0)
            }
        };
        assert_eq!(
            noxious_gas_source(column(vec![]), [0, 0, 0]),
            Some([0, 1, 0])
        );
        let deep = column(vec![water, water, 0]);
        assert_eq!(noxious_gas_source(deep, [0, 0, 0]), Some([0, 3, 0]));
        // Flowing water is passable but no source: the gas comes out there.
        let flow = column(vec![water, flowing]);
        assert_eq!(noxious_gas_source(flow, [0, 0, 0]), Some([0, 2, 0]));
        assert_eq!(
            noxious_gas_source(column(vec![water, stone]), [0, 0, 0]),
            None
        );
        assert_eq!(noxious_gas_source(column(vec![water; 5]), [0, 0, 0]), None);
    }
}
