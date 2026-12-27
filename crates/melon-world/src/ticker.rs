//! The block entities whose client ticker runs though the block entity
//! meshes draw nothing for them ([`crate::block_entity::TICKER_STATES`]),
//! and what of their data it reads.

use glam::DVec3;
use miraculix::cast::Cast;
use pumpkin_data::{Block, BlockId, BlockStateId};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_nbt::tag::NbtTag;
use uuid::Uuid;

use crate::physics::Aabb;
use crate::spawner::Spawner;

/// A block entity with a client ticker.
#[derive(Clone, Debug, PartialEq)]
pub struct Ticker {
    pub pos: [i32; 3],
    /// The game time it was made at (`PotentSulfurBlockEntity.setLevel`'s `eruptionTick`).
    pub since: i64,
    /// A vault's `VaultSharedData`; the default for the others.
    pub vault: VaultShared,
    /// A spawner's or trial spawner's mob and spin; the default for the others.
    pub spawner: Spawner,
}

/// `VaultSharedData`'s defaults: `connected_particles_range`.
pub const CONNECTED_PARTICLES_RANGE: f64 = 4.5;

/// What the client ticker reads of `VaultSharedData`.
#[derive(Clone, Debug, PartialEq)]
pub struct VaultShared {
    /// `hasDisplayItem`.
    pub display_item: bool,
    /// `connectedPlayers`, in order, without repeats.
    pub connected_players: Vec<Uuid>,
    /// `connectedParticlesRange`.
    pub connected_particles_range: f64,
}

impl Default for VaultShared {
    fn default() -> Self {
        Self {
            display_item: false,
            connected_players: Vec::new(),
            connected_particles_range: CONNECTED_PARTICLES_RANGE,
        }
    }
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

/// `VaultBlockEntity.loadAdditional`'s `shared_data` (`VaultSharedData.CODEC`,
/// every field lenient); `None` without it, which leaves the vault's as it was.
#[must_use]
pub fn vault_shared(tag: &NbtTag) -> Option<VaultShared> {
    let NbtTag::Compound(tag) = tag else {
        return None;
    };
    let shared = tag.get_compound("shared_data")?;
    // `ItemStack.lenientOptionalFieldOf`: what doesn't parse is empty.
    let display_item = shared.get_compound("display_item").is_some_and(|item| {
        let id = item.get_string("id").unwrap_or("air");
        let real = !matches!(id, "air" | "minecraft:air");
        real && item.get_int("count").is_none_or(|count| count > 0)
    });
    Some(VaultShared {
        display_item,
        connected_players: connected_players(shared),
        connected_particles_range: shared
            .get("connected_particles_range")
            .and_then(NbtTag::as_numeric_double)
            .unwrap_or(CONNECTED_PARTICLES_RANGE),
    })
}

/// `UUIDUtil.CODEC_LINKED_SET` read leniently: one bad entry empties it.
fn connected_players(shared: &NbtCompound) -> Vec<Uuid> {
    let Some(list) = shared.get_list("connected_players") else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(list.len());
    for tag in list {
        let Some(uuid) = uuid_of(tag) else {
            return Vec::new();
        };
        if !out.contains(&uuid) {
            out.push(uuid);
        }
    }
    out
}

/// `UUIDUtil.CODEC`: four ints (`NbtOps.getIntStream`, any numeric collection).
fn uuid_of(tag: &NbtTag) -> Option<Uuid> {
    let ints: Vec<i32> = match tag {
        NbtTag::IntArray(ints) => ints.clone(),
        NbtTag::ByteArray(bytes) => bytes.iter().map(|&b| i32::from(b)).collect(),
        NbtTag::LongArray(longs) => longs.iter().map(|&l| l.wrapping_as::<i32>()).collect(),
        NbtTag::List(list) => list
            .iter()
            .map(NbtTag::as_numeric_int)
            .collect::<Option<_>>()?,
        _ => return None,
    };
    let &[a, b, c, d] = ints.as_slice() else {
        return None;
    };
    let part = |i: i32| u128::from(i.wrapping_as::<u32>());
    Some(Uuid::from_u128(
        part(a) << 96 | part(b) << 64 | part(c) << 32 | part(d),
    ))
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

/// Where `PotentSulfurBlockEntity.LAUNCH_ENTITY_TICKER` pushes, and how hard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeyserLaunch {
    /// The column above the block, as high as nothing blocks it.
    pub area: Aabb,
    /// The water sources between the block and the gas source.
    pub water_blocks: i32,
}

impl GeyserLaunch {
    /// `GEYSER_BASE_LAUNCH_SPEED`.
    const BASE_SPEED: f32 = 0.3;
    /// `GEYSER_LAUNCH_FORCE`.
    const FORCE: f32 = 0.2;

    /// The ticker's velocity change for an entity it moves: a push up while
    /// slower than `0.3 + 0.1` a water block (`addDeltaMovement`).
    #[must_use]
    pub fn launched(&self, velocity: DVec3) -> DVec3 {
        let cap = f64::from(Self::BASE_SPEED) + f64::from(self.water_blocks) * 0.1;
        if velocity.y < cap {
            velocity + DVec3::new(0.0, f64::from(Self::FORCE), 0.0)
        } else {
            velocity
        }
    }
}

/// `PotentSulfurBlockEntity.LAUNCH_ENTITY_TICKER`'s reach for the potent
/// sulfur at `pos`: `None` without a gas source above it.
#[must_use]
pub fn geyser_launch(block_at: impl Fn([i32; 3]) -> u16, pos: [i32; 3]) -> Option<GeyserLaunch> {
    let source = noxious_gas_source(&block_at, pos)?;
    let water_blocks = source[1] - pos[1] - 1;
    let [x, y, z] = pos;
    // `getUnobstructedBlockCount` from the block above, six a water block.
    let limit = 6 * water_blocks;
    let open = (0..limit)
        .find(|&i| !geyser_passable(block_at([x, y + 1 + i, z])))
        .unwrap_or(limit);
    let above = DVec3::new(f64::from(x), f64::from(y + 1), f64::from(z));
    let cell = Aabb {
        min: above,
        max: above + DVec3::ONE,
    };
    let area = cell.expand_towards(DVec3::new(0.0, f64::from(open - 1), 0.0));
    Some(GeyserLaunch { area, water_blocks })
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
        let shown = |tag: &NbtTag| vault_shared(tag).map(|v| v.display_item);
        let item = with(compound(vec![("display_item", NbtTag::Compound(item))]));
        assert_eq!(shown(&item), Some(true));
        assert_eq!(shown(&with(NbtCompound::new())), Some(false));
        let air = compound(vec![("id", NbtTag::String("minecraft:air".into()))]);
        let air = with(compound(vec![("display_item", NbtTag::Compound(air))]));
        assert_eq!(shown(&air), Some(false));
        assert_eq!(shown(&NbtTag::Compound(NbtCompound::new())), None);
    }

    fn shared(entries: Vec<(&str, NbtTag)>) -> VaultShared {
        let tag = compound(vec![("shared_data", NbtTag::Compound(compound(entries)))]);
        vault_shared(&NbtTag::Compound(tag)).unwrap()
    }

    #[test]
    fn a_vault_keeps_its_connected_players_in_order_once_each() {
        let (a, b) = (
            Uuid::from_u128(0x0123_4567_89ab_cdef_fedc_ba98_7654_3210),
            Uuid::from_u128(7),
        );
        let list = vec![NbtTag::uuid(a), NbtTag::uuid(b), NbtTag::uuid(a)];
        let read = shared(vec![
            ("connected_players", NbtTag::List(list)),
            ("connected_particles_range", NbtTag::Int(6)),
        ]);
        assert_eq!(read.connected_players, [a, b]);
        assert!((read.connected_particles_range - 6.0).abs() < f64::EPSILON);
        // Four numbers in a list are a uuid too.
        let ints = [0, 0, 0, 7].map(NbtTag::Int).to_vec();
        let read = shared(vec![(
            "connected_players",
            NbtTag::List(vec![NbtTag::List(ints)]),
        )]);
        assert_eq!(read.connected_players, [b]);
    }

    #[test]
    fn a_bad_connected_player_empties_the_set_and_the_range_defaults() {
        let list = vec![
            NbtTag::uuid(Uuid::from_u128(1)),
            NbtTag::IntArray(vec![1, 2, 3]),
        ];
        let read = shared(vec![
            ("connected_players", NbtTag::List(list)),
            ("connected_particles_range", NbtTag::String("far".into())),
        ]);
        assert_eq!(read, VaultShared::default());
        assert!((read.connected_particles_range - 4.5).abs() < f64::EPSILON);
    }

    #[test]
    fn a_geyser_pushes_six_blocks_a_water_block_up_to_what_blocks_it() {
        let water = Block::WATER.default_state.id.as_u16();
        let stone = Block::STONE.default_state.id.as_u16();
        let column = |cells: Vec<u16>| {
            move |[_, y, _]: [i32; 3]| {
                usize::try_from(y - 1)
                    .ok()
                    .and_then(|i| cells.get(i).copied())
                    .unwrap_or(0)
            }
        };
        // No water: the cell above grown one down, onto the block itself.
        let dry = geyser_launch(column(vec![]), [0, 0, 0]).unwrap();
        assert_eq!(dry.water_blocks, 0);
        assert_eq!((dry.area.min.y, dry.area.max.y), (0.0, 2.0));
        let open = geyser_launch(column(vec![water, water]), [0, 0, 0]).unwrap();
        assert_eq!((open.water_blocks, open.area.max.y), (2, 13.0));
        let mut capped = vec![water, water, 0, 0, 0];
        capped.push(stone);
        let capped = geyser_launch(column(capped), [0, 0, 0]).unwrap();
        assert_eq!((capped.area.min.y, capped.area.max.y), (1.0, 6.0));
        assert_eq!(geyser_launch(column(vec![stone]), [0, 0, 0]), None);
    }

    #[test]
    fn a_geyser_launch_adds_its_force_only_below_the_speed_cap() {
        let launch = GeyserLaunch {
            area: Aabb {
                min: DVec3::ZERO,
                max: DVec3::ONE,
            },
            water_blocks: 2,
        };
        let slow = launch.launched(DVec3::new(0.1, 0.4, -0.2));
        assert_eq!(slow, DVec3::new(0.1, 0.4 + f64::from(0.2_f32), -0.2));
        // `0.3f + 2 * 0.1` is the cap.
        let cap = f64::from(0.3_f32) + 0.2;
        assert_eq!(launch.launched(DVec3::new(0.0, cap, 0.0)).y, cap);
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
