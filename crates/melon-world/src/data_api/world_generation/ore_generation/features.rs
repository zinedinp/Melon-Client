//! Vanilla's `ore_*` placed features (data pack `worldgen/placed_feature`)
//! and how their placement spreads blocks over the levels.

use miraculix::cast::Cast;
use pumpkin_data::dimension::Dimension;
use pumpkin_data::placed_feature::PlacedFeature;

/// A dimension's build range.
#[derive(Clone, Copy)]
pub(super) struct World {
    pub(super) min_y: i32,
    pub(super) height: i32,
}

impl World {
    pub(super) const fn of(dimension: &Dimension) -> Self {
        Self {
            min_y: dimension.min_y,
            height: dimension.height,
        }
    }
}

/// `VerticalAnchor`.
#[derive(Clone, Copy)]
enum Anchor {
    Absolute(i32),
    AboveBottom(i32),
    BelowTop(i32),
}

impl Anchor {
    /// `VerticalAnchor.resolveY`.
    const fn resolve(self, world: World) -> i32 {
        match self {
            Self::Absolute(y) => y,
            Self::AboveBottom(d) => world.min_y + d,
            Self::BelowTop(d) => world.min_y + world.height - 1 - d,
        }
    }
}

/// `HeightProvider`: uniform, or trapezoid with a plateau.
#[derive(Clone, Copy)]
enum Height {
    Uniform(Anchor, Anchor),
    Trapezoid(Anchor, Anchor, i32),
}

impl Height {
    /// The first y and the chance of each y from there on
    /// (`UniformHeight.sample`, `TrapezoidHeight.sample`).
    fn distribution(self, world: World) -> (i32, Vec<f64>) {
        let (Self::Uniform(lo, hi) | Self::Trapezoid(lo, hi, _)) = self;
        let (lo, hi) = (lo.resolve(world), hi.resolve(world));
        if lo > hi {
            return (lo, vec![1.0]);
        }
        let span = hi - lo;
        let levels = span.saturating_as::<usize>() + 1;
        let uniform = || (lo, vec![1.0 / levels.nearest_as::<f64>(); levels]);
        let Self::Trapezoid(_, _, plateau) = self else {
            return uniform();
        };
        if plateau >= span {
            return uniform();
        }
        // lo + randomBetweenInclusive(0, m) + randomBetweenInclusive(0, l).
        let l = (span - plateau) / 2;
        let m = span - l;
        let pairs = f64::from((m + 1) * (l + 1));
        let chances = (0..=span)
            .map(|d| f64::from(m.min(d) - (d - l).max(0) + 1) / pairs)
            .collect();
        (lo, chances)
    }
}

/// What a vein places: one block, or a stone and a deepslate variant.
#[derive(Clone, Copy)]
pub(super) enum Blocks {
    One(&'static str),
    Layered(&'static str, &'static str),
}

/// `OreFeature` or `ScatteredOreFeature`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Vein,
    Scattered,
}

/// One `ore_*` placed feature: `count` (its mean), `rarity_filter`,
/// `height_range` and its configured feature's `size` and blocks.
pub(super) struct OreFeature {
    pub(super) feature: PlacedFeature,
    count: f64,
    rarity: u16,
    height: Height,
    kind: Kind,
    size: u8,
    pub(super) blocks: Blocks,
}

impl OreFeature {
    /// Known approximation: a vein's blocks (`size` for `OreFeature`, `size / 2`
    /// for `ScatteredOreFeature`) are spread evenly over the levels it reaches
    /// around its origin (y - 2 - r ..= y + r, r = ceil(size / 16); scattered
    /// y - 1 ..= y + 1), ignoring blob overlap and
    /// `discard_chance_on_air_exposure`, so counts run somewhat high.
    fn vein(&self) -> (f64, i32, i32) {
        let size = f64::from(self.size);
        match self.kind {
            Kind::Vein => {
                let r = i32::from(self.size.div_ceil(16));
                (size, -2 - r, r)
            }
            Kind::Scattered => (size / 2.0, -1, 1),
        }
    }

    /// Expected blocks per chunk at each y of `world`, from its bottom.
    pub(super) fn per_level(&self, world: World) -> Vec<f64> {
        let mut values = vec![0.0; world.height.saturating_as::<usize>()];
        let per_chunk = self.count / f64::from(self.rarity);
        let (blocks, below, above) = self.vein();
        let share = per_chunk * blocks / f64::from(above - below + 1);
        let (start, chances) = self.height.distribution(world);
        for (origin, chance) in (start..).zip(chances) {
            for y in origin + below..=origin + above {
                if let Some(v) = (y - world.min_y)
                    .checked_as::<usize>()
                    .and_then(|i| values.get_mut(i))
                {
                    *v += chance * share;
                }
            }
        }
        values
    }
}

const fn abs(y: i32) -> Anchor {
    Anchor::Absolute(y)
}

const fn bottom(d: i32) -> Anchor {
    Anchor::AboveBottom(d)
}

const fn top(d: i32) -> Anchor {
    Anchor::BelowTop(d)
}

const fn uniform(lo: Anchor, hi: Anchor) -> Height {
    Height::Uniform(lo, hi)
}

const fn trapezoid(lo: Anchor, hi: Anchor) -> Height {
    Height::Trapezoid(lo, hi, 0)
}

const fn ore(
    feature: PlacedFeature,
    count: f64,
    rarity: u16,
    height: Height,
    size: u8,
    blocks: Blocks,
) -> OreFeature {
    OreFeature {
        feature,
        count,
        rarity,
        height,
        kind: Kind::Vein,
        size,
        blocks,
    }
}

/// Ancient debris: `ScatteredOreFeature`, once per chunk.
const fn scattered(feature: PlacedFeature, height: Height, size: u8) -> OreFeature {
    OreFeature {
        feature,
        count: 1.0,
        rarity: 1,
        height,
        kind: Kind::Scattered,
        size,
        blocks: Blocks::One("ancient_debris"),
    }
}

const fn layered(stone: &'static str, deepslate: &'static str) -> Blocks {
    Blocks::Layered(stone, deepslate)
}

const COAL: Blocks = layered("coal_ore", "deepslate_coal_ore");
const COPPER: Blocks = layered("copper_ore", "deepslate_copper_ore");
const DIAMOND: Blocks = layered("diamond_ore", "deepslate_diamond_ore");
const EMERALD: Blocks = layered("emerald_ore", "deepslate_emerald_ore");
const GOLD: Blocks = layered("gold_ore", "deepslate_gold_ore");
const INFESTED: Blocks = layered("infested_stone", "infested_deepslate");
const IRON: Blocks = layered("iron_ore", "deepslate_iron_ore");
const LAPIS: Blocks = layered("lapis_ore", "deepslate_lapis_ore");
const REDSTONE: Blocks = layered("redstone_ore", "deepslate_redstone_ore");
const NETHER_GOLD: Blocks = Blocks::One("nether_gold_ore");
const QUARTZ: Blocks = Blocks::One("nether_quartz_ore");

/// Vanilla's `ore_*` placed features (data pack `worldgen/placed_feature`).
#[rustfmt::skip]
pub(super) const ORES: &[OreFeature] = {
    use Blocks::One;
    use PlacedFeature as F;
    &[
        scattered(F::OreAncientDebrisLarge, trapezoid(abs(8), abs(24)), 3),
        scattered(F::OreDebrisSmall, uniform(bottom(8), top(8)), 2),
        ore(F::OreAndesiteLower, 2.0, 1, uniform(abs(0), abs(60)), 64, One("andesite")),
        ore(F::OreAndesiteUpper, 1.0, 6, uniform(abs(64), abs(128)), 64, One("andesite")),
        ore(F::OreBlackstone, 2.0, 1, uniform(abs(5), abs(31)), 33, One("blackstone")),
        ore(F::OreClay, 46.0, 1, uniform(bottom(0), abs(256)), 33, One("clay")),
        ore(F::OreCoalLower, 20.0, 1, trapezoid(abs(0), abs(192)), 17, COAL),
        ore(F::OreCoalUpper, 30.0, 1, uniform(abs(136), top(0)), 17, COAL),
        ore(F::OreCopper, 16.0, 1, trapezoid(abs(-16), abs(112)), 10, COPPER),
        ore(F::OreCopperLarge, 16.0, 1, trapezoid(abs(-16), abs(112)), 20, COPPER),
        ore(F::OreDiamond, 7.0, 1, trapezoid(bottom(-80), bottom(80)), 4, DIAMOND),
        ore(F::OreDiamondBuried, 4.0, 1, trapezoid(bottom(-80), bottom(80)), 8, DIAMOND),
        ore(F::OreDiamondLarge, 1.0, 9, trapezoid(bottom(-80), bottom(80)), 12, DIAMOND),
        ore(F::OreDiamondMedium, 2.0, 1, uniform(abs(-64), abs(-4)), 8, DIAMOND),
        ore(F::OreDioriteLower, 2.0, 1, uniform(abs(0), abs(60)), 64, One("diorite")),
        ore(F::OreDioriteUpper, 1.0, 6, uniform(abs(64), abs(128)), 64, One("diorite")),
        ore(F::OreDirt, 7.0, 1, uniform(abs(0), abs(160)), 33, One("dirt")),
        ore(F::OreEmerald, 100.0, 1, trapezoid(abs(-16), abs(480)), 3, EMERALD),
        ore(F::OreGold, 4.0, 1, trapezoid(abs(-64), abs(32)), 9, GOLD),
        ore(F::OreGoldDeltas, 20.0, 1, uniform(bottom(10), top(10)), 10, NETHER_GOLD),
        ore(F::OreGoldExtra, 50.0, 1, uniform(abs(32), abs(256)), 9, GOLD),
        // `count` is uniform 0..=1.
        ore(F::OreGoldLower, 0.5, 1, uniform(abs(-64), abs(-48)), 9, GOLD),
        ore(F::OreGoldNether, 10.0, 1, uniform(bottom(10), top(10)), 10, NETHER_GOLD),
        ore(F::OreGraniteLower, 2.0, 1, uniform(abs(0), abs(60)), 64, One("granite")),
        ore(F::OreGraniteUpper, 1.0, 6, uniform(abs(64), abs(128)), 64, One("granite")),
        ore(F::OreGravel, 14.0, 1, uniform(bottom(0), top(0)), 33, One("gravel")),
        ore(F::OreGravelNether, 2.0, 1, uniform(abs(5), abs(41)), 33, One("gravel")),
        ore(F::OreInfested, 14.0, 1, uniform(bottom(0), abs(63)), 9, INFESTED),
        ore(F::OreIronMiddle, 10.0, 1, trapezoid(abs(-24), abs(56)), 9, IRON),
        ore(F::OreIronSmall, 10.0, 1, uniform(bottom(0), abs(72)), 4, IRON),
        ore(F::OreIronUpper, 90.0, 1, trapezoid(abs(80), abs(384)), 9, IRON),
        ore(F::OreLapis, 2.0, 1, trapezoid(abs(-32), abs(32)), 7, LAPIS),
        ore(F::OreLapisBuried, 4.0, 1, uniform(bottom(0), abs(64)), 7, LAPIS),
        ore(F::OreMagma, 4.0, 1, uniform(abs(27), abs(36)), 33, One("magma_block")),
        ore(F::OreQuartzDeltas, 32.0, 1, uniform(bottom(10), top(10)), 14, QUARTZ),
        ore(F::OreQuartzNether, 16.0, 1, uniform(bottom(10), top(10)), 14, QUARTZ),
        ore(F::OreRedstone, 4.0, 1, uniform(bottom(0), abs(15)), 8, REDSTONE),
        ore(F::OreRedstoneLower, 8.0, 1, trapezoid(bottom(-32), bottom(32)), 8, REDSTONE),
        ore(F::OreSoulSand, 12.0, 1, uniform(bottom(0), abs(31)), 12, One("soul_sand")),
        ore(F::OreTuff, 2.0, 1, uniform(bottom(0), abs(0)), 64, One("tuff")),
    ]
};
