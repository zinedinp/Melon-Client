//! A chunk column's blocks.

use std::sync::Arc;

use crate::biome::ChunkBiomes;
use crate::dimension::Height;
use miraculix::cast::Cast;

pub use crate::section::{BLOCKS_PER_SECTION, Section};
/// `DataLayer.SIZE`: 4096 nibbles packed into 2048 bytes.
pub const LIGHT_NIBBLES: usize = 2048;

/// `DataLayer.get(index)`: even indices in the low nibble, odd in the high.
#[inline]
pub(crate) fn nibble(data: &[u8; LIGHT_NIBBLES], index: usize) -> u8 {
    data[index >> 1] >> ((index & 1) * 4) & 15
}

/// One 16³ light layer: empty (all 0), one level everywhere (open sky,
/// all 15: no 2 KiB kept for it), or packed nibbles (`DataLayer`).
#[derive(Clone, Debug)]
pub enum LightSection {
    Empty,
    /// The same level `1..=15` everywhere.
    Uniform(u8),
    Data(Arc<[u8; LIGHT_NIBBLES]>),
}

impl LightSection {
    /// `SkyLightSectionStorage.repeatFirstLayer`: the lowest row (y 0)
    /// throughout, what a section below reads of this one.
    #[must_use]
    pub(crate) fn repeat_first_row(&self) -> Self {
        match self {
            Self::Empty | Self::Uniform(_) => self.clone(),
            Self::Data(data) => {
                // y 0 is the first 256 nibbles: 128 bytes.
                let mut first = [0u8; 128];
                first.copy_from_slice(&data[..128]);
                let mut out = [0u8; LIGHT_NIBBLES];
                out.as_chunks_mut::<128>().0.fill(first);
                Self::from_bytes(&out)
            }
        }
    }

    /// `DataLayer.get` at section-local `0..16`.
    #[must_use]
    pub fn get(&self, x: usize, y: usize, z: usize) -> u8 {
        match self {
            Self::Empty => 0,
            Self::Uniform(level) => *level,
            Self::Data(data) => nibble(data, y * 256 + z * 16 + x),
        }
    }

    /// A `DataLayer` from the wire.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let Some(&first) = bytes.first() else {
            return Self::Empty;
        };
        if bytes.len() != LIGHT_NIBBLES {
            return Self::Empty;
        }
        if first & 15 == first >> 4 && bytes.iter().all(|&b| b == first) {
            return match first & 15 {
                0 => Self::Empty,
                level => Self::Uniform(level),
            };
        }
        match Arc::<[u8]>::from(bytes).try_into() {
            Ok(data) => Self::Data(data),
            Err(_) => Self::Empty,
        }
    }

    /// `DataLayer.set` at section-local `0..16`.
    pub fn set(&mut self, x: usize, y: usize, z: usize, value: u8) {
        let value = value & 15;
        let index = y * 256 + z * 16 + x;
        let i = index >> 1;
        let even = index & 1 == 0;
        match self {
            Self::Empty if value == 0 => {}
            Self::Empty => {
                let mut data = [0u8; LIGHT_NIBBLES];
                data[i] = if even { value } else { value << 4 };
                *self = Self::Data(Arc::new(data));
            }
            Self::Uniform(level) if *level == value => {}
            Self::Uniform(level) => {
                let mut data = [*level | *level << 4; LIGHT_NIBBLES];
                data[i] = if even {
                    (data[i] & 0xF0) | value
                } else {
                    (data[i] & 0x0F) | (value << 4)
                };
                *self = Self::Data(Arc::new(data));
            }
            Self::Data(data) => {
                let bytes = Arc::make_mut(data);
                if even {
                    bytes[i] = (bytes[i] & 0xF0) | value;
                } else {
                    bytes[i] = (bytes[i] & 0x0F) | (value << 4);
                }
            }
        }
    }
}

/// One bit per light section of a column, bottom first: 256, as many as
/// the tallest dimension (4064 blocks) has. Copy, no allocation.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct SlotMask([u64; 4]);

impl SlotMask {
    /// Bits `0..n`.
    #[must_use]
    pub fn first(n: usize) -> Self {
        Self(std::array::from_fn(|w| match n.saturating_sub(w * 64) {
            0 => 0,
            b if b >= 64 => u64::MAX,
            b => (1 << b) - 1,
        }))
    }

    /// A packet's `BitSet` words, as far as they go.
    #[must_use]
    pub fn from_words(words: &[u64]) -> Self {
        Self(std::array::from_fn(|w| words.get(w).copied().unwrap_or(0)))
    }

    #[must_use]
    pub fn get(self, i: usize) -> bool {
        i < 256 && self.0[i / 64] >> (i % 64) & 1 != 0
    }

    pub fn set(&mut self, i: usize) {
        if i < 256 {
            self.0[i / 64] |= 1 << (i % 64);
        }
    }

    fn clear(&mut self, i: usize) {
        if i < 256 {
            self.0[i / 64] &= !(1 << (i % 64));
        }
    }

    #[must_use]
    pub fn is_empty(self) -> bool {
        self.0 == [0; 4]
    }

    #[must_use]
    pub fn or(self, other: Self) -> Self {
        Self(std::array::from_fn(|w| self.0[w] | other.0[w]))
    }

    fn and(self, other: Self) -> Self {
        Self(std::array::from_fn(|w| self.0[w] & other.0[w]))
    }

    fn xor(self, other: Self) -> Self {
        Self(std::array::from_fn(|w| self.0[w] ^ other.0[w]))
    }

    /// Every bit set and the ones beside it, within the first `n`:
    /// vanilla keeps a layer for a section with blocks and those above and
    /// below it.
    #[must_use]
    pub fn spread(self, n: usize) -> Self {
        let w = self.0;
        let up = std::array::from_fn(|i| w[i] << 1 | if i > 0 { w[i - 1] >> 63 } else { 0 });
        let down = std::array::from_fn(|i| w[i] >> 1 | w.get(i + 1).map_or(0, |&v| v << 63));
        self.or(Self(up)).or(Self(down)).and(Self::first(n))
    }

    /// The bits set, highest first.
    pub fn iter_down(self) -> impl Iterator<Item = usize> {
        (0..4).rev().flat_map(move |w| {
            let mut word = self.0[w];
            std::iter::from_fn(move || {
                (word != 0).then(|| {
                    let bit = 63 - word.leading_zeros().wrapping_as::<usize>();
                    word &= !(1 << bit);
                    w * 64 + bit
                })
            })
        })
    }

    /// The light sections of a column's world sections with blocks in
    /// `non_empty` (`hasOnlyAir` false): world section `w` is light section `w + 1`.
    #[must_use]
    pub fn with_blocks(non_empty: &[u16]) -> Self {
        let mut mask = Self::default();
        for (w, _) in non_empty.iter().enumerate().filter(|&(_, &n)| n > 0) {
            mask.set(w + 1);
        }
        mask
    }
}

/// Sky and block light for one chunk column, including the extra sections below and above,
/// kept the way vanilla's client keeps it (`LayerLightSectionStorage`,
/// `SkyLightSectionStorage`).
///
/// Vanilla keeps a light layer only for a section that holds blocks or
/// borders one that does (any of its 26 neighbours, across chunks:
/// `storingLightForSection`); [`Level`](crate::level::Level) says which
/// those are ([`Self::set_stored`]). What the server sends for any other
/// section is held back (`queuedSections`) until it is kept. A read there
/// finds no layer: block light is 0, sky light is the lowest row of the
/// next kept layer above, and 15 above the highest
/// (`SkyLightSectionStorage.getLightValue`).
///
/// `sky` and `block` are what reads see, one layer per light section, with
/// that already worked out, so a read stays one index. Each change says
/// which sections it changed, for the meshes to follow.
#[derive(Clone, Debug)]
pub struct ChunkLight {
    height: Height,
    has_skylight: bool,
    /// What a sky read sees in each light section, bottom to top.
    pub(crate) sky: Vec<LightSection>,
    /// What a block light read sees in each light section, bottom to top.
    pub(crate) block: Vec<LightSection>,
    /// The light sections vanilla keeps a layer for.
    stored: SlotMask,
    /// Sky the server sent for sections without a layer, kept for when they get one.
    queued_sky: Vec<Option<LightSection>>,
    /// Block light the server sent for sections without a layer.
    queued_block: Vec<Option<LightSection>>,
}

/// An overworld column the server sent dark: every section named empty.
#[cfg(test)]
impl Default for ChunkLight {
    fn default() -> Self {
        let mut light = Self::new(Height::OVERWORLD);
        light.queued_sky.fill(Some(LightSection::Empty));
        light.queued_block.fill(Some(LightSection::Empty));
        light
    }
}

impl ChunkLight {
    /// A column of `height` before vanilla's `enableChunkLight`: no section
    /// keeps a layer yet (sky reads 15, block light 0), and what
    /// [`Self::apply`] gets is held back until [`Self::set_stored`] says
    /// which sections keep one.
    #[must_use]
    pub fn new(height: Height) -> Self {
        let n = height.light_sections();
        Self {
            height,
            has_skylight: true,
            sky: vec![LightSection::Uniform(15); n],
            block: vec![LightSection::Empty; n],
            stored: SlotMask::default(),
            queued_sky: vec![None; n],
            queued_block: vec![None; n],
        }
    }

    /// Whether this column has a sky light engine (overworld / end).
    #[must_use]
    pub fn has_skylight(&self) -> bool {
        self.has_skylight
    }

    /// Nether: no sky light engine, every sky read is 0, including above the world.
    pub(crate) fn disable_skylight(&mut self) {
        self.has_skylight = false;
        self.sky.fill(LightSection::Empty);
        self.queued_sky.fill(None);
    }

    /// Sky light `level` in every world section of an overworld column.
    #[cfg(test)]
    pub(crate) fn filled_sky(level: u8) -> Self {
        Self::filled_sky_in(Height::OVERWORLD, level)
    }

    /// Sky light `level` in every world section of a `height` column, as
    /// the server would send it.
    #[cfg(test)]
    pub(crate) fn filled_sky_in(height: Height, level: u8) -> Self {
        let mut light = Self::new(height);
        let nibble = level & 15;
        let section = LightSection::from_bytes(&[nibble | (nibble << 4); LIGHT_NIBBLES]);
        for slot in light.queued_sky.iter_mut().skip(1).take(height.sections()) {
            *slot = Some(section.clone());
        }
        light
    }

    /// Every section keeping a layer, as if blocks were all through: for
    /// tests of a column alone.
    #[cfg(test)]
    pub(crate) fn keep_all(mut self) -> Self {
        self.set_stored(SlotMask::first(self.sky.len()));
        self
    }

    /// World Y above the column's top light section: open sky.
    #[must_use]
    pub fn max_y(&self) -> i32 {
        self.height.light_max_y()
    }

    /// World Y of the column's lowest light section.
    #[must_use]
    pub fn min_y(&self) -> i32 {
        self.height.light_min_y()
    }

    /// The light section holding world `y`, if the column has one.
    fn slot(&self, y: i32) -> Option<usize> {
        let slot = (y - self.height.light_min_y()) >> 4;
        usize::try_from(slot)
            .ok()
            .filter(|&i| i < self.height.light_sections())
    }

    /// What a sky read sees in each light section, bottom to top.
    #[must_use]
    pub fn sky_layers(&self) -> &[LightSection] {
        &self.sky
    }

    /// What a block light read sees in each light section, bottom to top.
    #[must_use]
    pub fn block_layers(&self) -> &[LightSection] {
        &self.block
    }

    /// The light sections vanilla keeps a layer for.
    #[must_use]
    pub(crate) fn stored(&self) -> SlotMask {
        self.stored
    }

    /// Whether vanilla keeps a layer for the light section holding world `y`.
    #[cfg(test)]
    pub(crate) fn stored_at(&self, y: i32) -> bool {
        self.slot(y).is_some_and(|i| self.stored.get(i))
    }

    /// Block and sky at world `(x, y, z)`. Above the column sky is 15 when
    /// this dimension has a sky, below it both are 0.
    #[must_use]
    pub fn at(&self, x: i32, y: i32, z: i32) -> (u8, u8) {
        match self.slot(y) {
            Some(i) => {
                let (lx, ly, lz) = (
                    (x & 15).wrapping_as::<usize>(),
                    (y & 15).wrapping_as::<usize>(),
                    (z & 15).wrapping_as::<usize>(),
                );
                (self.block[i].get(lx, ly, lz), self.sky[i].get(lx, ly, lz))
            }
            None => (
                0,
                if y >= self.height.light_max_y() && self.has_skylight {
                    15
                } else {
                    0
                },
            ),
        }
    }

    /// One layer at world `(x, y, z)`.
    #[cfg(test)]
    pub(crate) fn layer_at(&self, sky: bool, x: i32, y: i32, z: i32) -> Option<u8> {
        let i = self.slot(y)?;
        let layer = if sky { &self.sky } else { &self.block };
        Some(layer[i].get(
            (x & 15).wrapping_as::<usize>(),
            (y & 15).wrapping_as::<usize>(),
            (z & 15).wrapping_as::<usize>(),
        ))
    }

    /// Writes one layer at world `(x, y, z)` (`setStoredLevel`). No-op
    /// outside the column and for sky without a sky engine. A section
    /// without a layer takes it into what is held back for it (vanilla's
    /// engine never writes there; a column being built does). The sections
    /// below without a layer that read the change, for remeshing.
    pub fn set_layer(&mut self, sky: bool, x: i32, y: i32, z: i32, value: u8) -> SlotMask {
        let mut below = SlotMask::default();
        let Some(slot) = self.slot(y) else {
            return below;
        };
        if sky && !self.has_skylight {
            return below;
        }
        let (lx, ly, lz) = (
            (x & 15).wrapping_as::<usize>(),
            (y & 15).wrapping_as::<usize>(),
            (z & 15).wrapping_as::<usize>(),
        );
        if !self.stored.get(slot) {
            let queued = if sky {
                &mut self.queued_sky
            } else {
                &mut self.queued_block
            };
            queued[slot]
                .get_or_insert(LightSection::Empty)
                .set(lx, ly, lz, value);
            return below;
        }
        let layer = if sky { &mut self.sky } else { &mut self.block };
        layer[slot].set(lx, ly, lz, value);
        // The sections without a layer below read this lowest row all through.
        if sky && ly == 0 {
            let mut under = slot;
            while under > 0 && !self.stored.get(under - 1) {
                under -= 1;
                for row in 0..16 {
                    self.sky[under].set(lx, row, lz, value);
                }
                below.set(under);
            }
        }
        below
    }

    /// Puts a whole layer into kept section `slot`, as vanilla's engine
    /// would write it level by level; sky reaches the sections without a
    /// layer below. No-op for a section without a layer, and for sky
    /// without a sky engine.
    pub(crate) fn put_layer(&mut self, sky: bool, slot: usize, layer: LightSection) {
        if slot >= self.sky.len() || !self.stored.get(slot) || (sky && !self.has_skylight) {
            return;
        }
        if sky {
            self.sky[slot] = layer;
            let mut dirty = SlotMask::default();
            dirty.set(slot);
            self.resolve_sky(dirty);
        } else {
            self.block[slot] = layer;
        }
    }

    /// Writes block and sky at world `(x, y, z)`. No-op outside the column.
    #[cfg(test)]
    pub fn set(&mut self, x: i32, y: i32, z: i32, block: u8, sky: u8) {
        self.set_layer(false, x, y, z, block);
        self.set_layer(true, x, y, z, sky);
    }

    /// `ClientboundLightUpdatePacketData` (`ClientPacketListener.readSectionList`):
    /// the sections a mask names take the next array, those the empty mask
    /// names an empty layer; a section without a layer holds them back.
    /// The sections whose light changed.
    pub fn apply(&mut self, update: &LightUpdate) -> SlotMask {
        let mut changed = apply_layer(
            &mut self.block,
            &mut self.queued_block,
            self.stored,
            &update.block_mask,
            &update.empty_block_mask,
            &update.block,
        );
        if self.has_skylight {
            let sky = apply_layer(
                &mut self.sky,
                &mut self.queued_sky,
                self.stored,
                &update.sky_mask,
                &update.empty_sky_mask,
                &update.sky,
            );
            changed = changed.or(sky).or(self.resolve_sky(sky));
        }
        changed
    }

    /// Which light sections vanilla keeps a layer for. A section that gets
    /// one takes what the server held back for it, or else
    /// `createDataLayer`'s; one that loses it holds its layer back
    /// (`markNewInconsistencies`, the column's data retained). The sections
    /// whose light changed.
    pub(crate) fn set_stored(&mut self, stored: SlotMask) -> SlotMask {
        let stored = stored.and(SlotMask::first(self.sky.len()));
        let toggled = stored.xor(self.stored);
        if toggled.is_empty() {
            return toggled;
        }
        // Top down, so a new layer finds the kept ones above it.
        for i in toggled.iter_down() {
            if stored.get(i) {
                self.stored.set(i);
                if self.has_skylight {
                    self.sky[i] = match self.queued_sky[i].take() {
                        Some(layer) => layer,
                        None => self.sky_above(i),
                    };
                }
                self.block[i] = self.queued_block[i].take().unwrap_or(LightSection::Empty);
            } else {
                self.stored.clear(i);
                if self.has_skylight {
                    self.queued_sky[i] = Some(self.sky[i].clone());
                }
                self.queued_block[i] =
                    Some(std::mem::replace(&mut self.block[i], LightSection::Empty));
            }
        }
        toggled.or(self.resolve_sky(toggled))
    }

    /// Sky in a section without a layer of its own: the lowest row of the
    /// next kept layer above, all the way down; 15 above the highest.
    fn sky_above(&self, slot: usize) -> LightSection {
        (slot + 1..self.sky.len())
            .find(|&i| self.stored.get(i))
            .map_or(LightSection::Uniform(15), |i| {
                self.sky[i].repeat_first_row()
            })
    }

    /// Works out sky again in the sections without a layer that read a
    /// section in `dirty` (changed, or got or lost its layer). The ones it
    /// changed.
    fn resolve_sky(&mut self, dirty: SlotMask) -> SlotMask {
        let mut changed = SlotMask::default();
        if !self.has_skylight || dirty.is_empty() {
            return changed;
        }
        // The kept layer above (none: open sky), whether it is dirty, and
        // its lowest row once worked out.
        let mut source = None;
        let mut run_dirty = false;
        let mut repeated = None;
        for i in (0..self.sky.len()).rev() {
            if self.stored.get(i) {
                source = Some(i);
                run_dirty = dirty.get(i);
                repeated = None;
                continue;
            }
            run_dirty |= dirty.get(i);
            if !run_dirty {
                continue;
            }
            let layer = repeated
                .get_or_insert_with(|| {
                    source.map_or(LightSection::Uniform(15), |s| {
                        self.sky[s].repeat_first_row()
                    })
                })
                .clone();
            self.sky[i] = layer;
            changed.set(i);
        }
        changed
    }
}

/// Puts each section `mask` or `empty` names into `kept` when it has a
/// layer, into `queued` when not, `mask` first as vanilla reads them. The
/// kept sections it changed.
fn apply_layer(
    kept: &mut [LightSection],
    queued: &mut [Option<LightSection>],
    stored: SlotMask,
    mask: &[u64],
    empty: &[u64],
    arrays: &[LightSection],
) -> SlotMask {
    let (mask, empty) = (SlotMask::from_words(mask), SlotMask::from_words(empty));
    let mut changed = SlotMask::default();
    let mut next = 0;
    for (i, (layer, held)) in kept.iter_mut().zip(queued.iter_mut()).enumerate() {
        let data = if mask.get(i) {
            let Some(array) = arrays.get(next) else {
                continue;
            };
            next += 1;
            array.clone()
        } else if empty.get(i) {
            LightSection::Empty
        } else {
            continue;
        };
        if stored.get(i) {
            *layer = data;
            changed.set(i);
        } else {
            *held = Some(data);
        }
    }
    changed
}

/// One `ClientboundLightUpdatePacketData`.
#[derive(Clone, Debug, Default)]
pub struct LightUpdate {
    pub sky_mask: Vec<u64>,
    pub block_mask: Vec<u64>,
    pub empty_sky_mask: Vec<u64>,
    pub empty_block_mask: Vec<u64>,
    pub sky: Vec<LightSection>,
    pub block: Vec<LightSection>,
}

/// Cheap to clone.
#[derive(Clone)]
pub struct Chunk {
    pub x: i32,
    pub z: i32,
    /// The dimension's height this column was built for.
    pub height: Height,
    pub sections: Vec<Arc<Section>>,
    pub light: Arc<ChunkLight>,
    /// The biome of each block.
    pub biomes: Arc<ChunkBiomes>,
    /// What the blocks held when the chunk was built. Boxed: it is taken out as the
    /// level takes the chunk, and would make every packet's event as large.
    pub scan: Box<ChunkScan>,
    /// Blocks other than air in each section (`LevelChunkSection.nonEmptyBlockCount`,
    /// as the chunk packet gives it): a section with none `hasOnlyAir`.
    pub non_empty: Vec<u16>,
}

/// What the level indexes when a chunk arrives, worked out where the chunk is decoded.
#[derive(Clone, Default, Debug)]
pub struct ChunkScan {
    /// World positions of the blocks a block entity renderer draws.
    pub block_entities: Vec<[i32; 3]>,
    /// The player heads among them that name whose head they are.
    pub heads: Vec<([i32; 3], crate::head_profile::HeadProfile)>,
    /// The signs, with their text.
    pub signs: Vec<([i32; 3], crate::sign::Sign)>,
    /// The structure and jigsaw blocks, with what they hold.
    pub operator_blocks: Vec<([i32; 3], crate::operator_block::OperatorBlock)>,
    /// World positions of the blocks with a client ticker but nothing drawn
    /// ([`crate::block_entity::TICKER_STATES`]).
    pub tickers: Vec<[i32; 3]>,
    /// The vaults among them with a `shared_data`, and what it holds.
    pub vaults: Vec<([i32; 3], crate::ticker::VaultShared)>,
    /// The spawners and trial spawners among them whose tag came along.
    pub spawners: Vec<([i32; 3], crate::spawner::Spawner)>,
}

impl ChunkScan {
    #[must_use]
    pub fn of(x: i32, z: i32, min_y: i32, sections: &[Section]) -> Self {
        let mut scan = Self::default();
        for (s, section) in sections.iter().enumerate() {
            scan.add_section(x, z, min_y, s, section);
        }
        scan
    }

    /// TODO(perf): small. A section whose palette may hold a block entity
    /// is then read block by block (`Section::iter`, one `get` each, on the
    /// connection thread). Mark the matching palette indices once and scan
    /// the decoded section (`Section::copy_to`) or its packed indices.
    pub fn add_section(&mut self, x: i32, z: i32, min_y: i32, s: usize, section: &Section) {
        let kinds = &*crate::block_entity::KIND_STATES;
        let tickers = &*crate::block_entity::TICKER_STATES;
        if !section.may_hold(|id| kinds.contains(id) || tickers.contains(id)) {
            return;
        }
        for (i, id) in section.iter().enumerate() {
            let list = if kinds.contains(id) {
                &mut self.block_entities
            } else if tickers.contains(id) {
                &mut self.tickers
            } else {
                continue;
            };
            let (lx, ly, lz) = (
                i.wrapping_as::<i32>() & 15,
                i.wrapping_as::<i32>() >> 8,
                i.wrapping_as::<i32>() >> 4 & 15,
            );
            list.push([
                x * 16 + lx,
                min_y + s.wrapping_as::<i32>() * 16 + ly,
                z * 16 + lz,
            ]);
        }
    }
}

impl Chunk {
    /// An overworld-based column of `sections`, for tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(x: i32, z: i32, sections: Vec<Section>) -> Self {
        let height = Height {
            min_y: Height::OVERWORLD.min_y,
            height: sections.len().wrapping_as::<i32>() * 16,
        };
        Self {
            x,
            z,
            height,
            scan: Box::new(ChunkScan::of(x, z, height.min_y, &sections)),
            biomes: Arc::new(ChunkBiomes::uniform(0, sections.len())),
            non_empty: sections.iter().map(Section::non_air_count).collect(),
            sections: sections.into_iter().map(Arc::new).collect(),
            light: Arc::new(ChunkLight::new(height)),
        }
    }

    /// A chunk from sections already shared, with the blocks other than
    /// air in each as the server counted them (the chunk packet's
    /// `nonEmptyBlockCount`, which vanilla goes by).
    #[must_use]
    pub fn from_shared(
        x: i32,
        z: i32,
        height: Height,
        sections: Vec<Arc<Section>>,
        non_empty: Vec<u16>,
        biomes: ChunkBiomes,
        scan: ChunkScan,
    ) -> Self {
        Self {
            x,
            z,
            height,
            sections,
            non_empty,
            light: Arc::new(ChunkLight::new(height)),
            biomes: Arc::new(biomes),
            scan: Box::new(scan),
        }
    }

    /// The column with `light`, keeping the layers vanilla would for this
    /// column alone; [`Level`](crate::level::Level) adds its neighbours'.
    #[must_use]
    pub fn with_light(mut self, mut light: ChunkLight) -> Self {
        let n = self.height.light_sections();
        light.set_stored(SlotMask::with_blocks(&self.non_empty).spread(n));
        self.light = Arc::new(light);
        self
    }

    #[cfg(test)]
    pub(crate) fn with_biomes(mut self, biomes: crate::biome::ChunkBiomes) -> Self {
        self.biomes = Arc::new(biomes);
        self
    }

    /// World Y of the column's lowest block.
    #[must_use]
    pub fn block_state(&self, [x, y, z]: [i32; 3]) -> Option<u16> {
        let s = usize::try_from((y - self.height.min_y) >> 4).ok()?;
        Some(self.sections.get(s)?.get(Section::index_of_block(x, y, z)))
    }

    #[must_use]
    pub fn min_y(&self) -> i32 {
        self.height.min_y
    }
}

/// `id` is a registry block-state ID, not a block ID.
fn block_name(id: u16) -> String {
    match id {
        0 => "air".to_string(),
        1 => "stone".to_string(),
        9 => "grass_block".to_string(),
        10 => "dirt".to_string(),
        other => format!("?{other}"),
    }
}

impl Chunk {
    /// One line per non-empty section.
    #[must_use]
    pub fn describe(&self) -> String {
        use std::collections::BTreeMap;
        use std::fmt::Write;

        let mut out = String::new();
        for (i, section) in self.sections.iter().enumerate() {
            let y0 = self.height.min_y + i.wrapping_as::<i32>() * 16;
            let mut counts: BTreeMap<u16, u32> = BTreeMap::new();
            for id in section.iter() {
                if id != 0 {
                    *counts.entry(id).or_insert(0) += 1;
                }
            }
            if counts.is_empty() {
                continue;
            }
            let _ = write!(out, "  y {y0}..{}: ", y0 + 15);
            for (id, count) in &counts {
                let _ = write!(out, "{}={count} ", block_name(*id));
            }
            out.push('\n');
        }
        if out.is_empty() {
            out.push_str("  (all air)\n");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layer_of_one_level_keeps_no_array() {
        let sky = LightSection::from_bytes(&[0xFF; LIGHT_NIBBLES]);
        assert!(matches!(sky, LightSection::Uniform(15)));
        assert_eq!(sky.get(3, 9, 15), 15);
        assert!(matches!(
            LightSection::from_bytes(&[0; LIGHT_NIBBLES]),
            LightSection::Empty
        ));
        // Two levels a byte: not one level.
        assert!(matches!(
            LightSection::from_bytes(&[0x5A; LIGHT_NIBBLES]),
            LightSection::Data(_)
        ));
        let mut lit = LightSection::from_bytes(&[0x77; LIGHT_NIBBLES]);
        lit.set(1, 2, 3, 7);
        assert!(
            matches!(lit, LightSection::Uniform(7)),
            "the same level keeps it"
        );
        lit.set(1, 2, 3, 4);
        assert_eq!(
            (lit.get(1, 2, 3), lit.get(0, 2, 3), lit.get(15, 15, 15)),
            (4, 7, 7)
        );
        assert!(matches!(lit, LightSection::Data(_)));
    }

    #[test]
    fn nibble_round_trip_and_filled_sky() {
        let mut data = [0u8; LIGHT_NIBBLES];
        data[0] = 0xA5;
        let section = LightSection::from_bytes(&data);
        assert_eq!(section.get(0, 0, 0), 5);
        assert_eq!(section.get(1, 0, 0), 10);

        let light = ChunkLight::filled_sky(15).keep_all();
        assert_eq!(light.at(0, -64, 0), (0, 15));
        assert_eq!(light.at(8, 64, 8), (0, 15));
        // The padding sections were sent nothing: `createDataLayer` repeats
        // the lowest row of the kept layer above, or 15 at the top.
        assert_eq!(light.at(0, -80, 0), (0, 15));
        assert_eq!(light.at(0, 320, 0), (0, 15));
        assert_eq!(light.at(0, 336, 0), (0, 15));
        assert_eq!(light.at(0, -96, 0), (0, 0));
    }

    #[test]
    fn slot_masks_spread_across_words() {
        let mut m = SlotMask::default();
        for i in [0, 63, 64, 200] {
            m.set(i);
        }
        let spread = m.spread(256);
        let got: Vec<usize> = spread.iter_down().collect();
        assert_eq!(got, [201, 200, 199, 65, 64, 63, 62, 1, 0]);
        assert_eq!(m.spread(64).iter_down().collect::<Vec<_>>(), [63, 62, 1, 0]);
        assert_eq!(SlotMask::first(26).iter_down().count(), 26);
        assert_eq!(SlotMask::first(256).iter_down().count(), 256);
        assert_eq!(
            SlotMask::with_blocks(&[0, 5, 0])
                .spread(5)
                .iter_down()
                .collect::<Vec<_>>(),
            [3, 2, 1]
        );
    }

    /// Without a layer kept, sky is 15 everywhere (above the highest kept
    /// one), block light 0; a dimension without a sky reads 0.
    #[test]
    fn a_column_without_layers_is_open_sky() {
        let light = ChunkLight::new(Height::OVERWORLD);
        assert_eq!(light.at(0, 64, 0), (0, 15));
        assert_eq!(light.at(0, 320, 0), (0, 15));
        assert_eq!(light.at(0, 336, 0), (0, 15));
        assert_eq!(light.at(0, -80, 0), (0, 15));
        assert_eq!(light.at(0, -96, 0), (0, 0));
        let mut nether = ChunkLight::new(Height::NETHER);
        nether.disable_skylight();
        assert_eq!(nether.at(0, 64, 0), (0, 0));
        assert_eq!(nether.at(0, 256, 0), (0, 0));
        assert_eq!(nether.at(0, 272, 0), (0, 0));
    }

    #[test]
    fn apply_replaces_named_sections() {
        let mut light = ChunkLight::filled_sky(15).keep_all();
        light.apply(&LightUpdate {
            sky_mask: vec![],
            block_mask: vec![],
            empty_sky_mask: vec![1 << 5],
            empty_block_mask: vec![],
            sky: vec![],
            block: vec![],
        });
        assert_eq!(light.at(0, 0, 0), (0, 0));
        assert_eq!(light.at(0, 16, 0), (0, 15));
    }

    /// A section named in both masks takes the array, and the arrays after
    /// it stay in step (`readSectionList` asks the data mask first).
    #[test]
    fn the_data_mask_comes_before_the_empty_one() {
        let mut light = ChunkLight::new(Height::OVERWORLD).keep_all();
        light.apply(&LightUpdate {
            sky_mask: vec![1 << 5 | 1 << 6],
            empty_sky_mask: vec![1 << 5],
            sky: vec![LightSection::Uniform(7), LightSection::Uniform(9)],
            ..LightUpdate::default()
        });
        assert_eq!(light.at(0, 0, 0), (0, 7));
        assert_eq!(light.at(0, 16, 0), (0, 9));
    }

    /// What the server sends for a section vanilla keeps no layer for is
    /// held back: sky there is the lowest row of the kept layer above (15
    /// above the highest), until the section keeps a layer and takes it.
    #[test]
    fn sections_without_a_layer_read_the_layer_above() {
        let mut light = ChunkLight::new(Height::OVERWORLD);
        let mut row = [0u8; LIGHT_NIBBLES];
        // Lowest row 4, the rest 9.
        row.fill(0x99);
        row[..128].fill(0x44);
        light.apply(&LightUpdate {
            sky_mask: vec![1 << 5 | 1 << 6],
            sky: vec![LightSection::Uniform(2), LightSection::from_bytes(&row)],
            ..LightUpdate::default()
        });
        // Nothing kept yet: open sky.
        assert_eq!(light.at(0, 0, 0), (0, 15));
        let mut stored = SlotMask::default();
        stored.set(6);
        assert!(!light.set_stored(stored).is_empty());
        assert_eq!(light.at(0, 16, 0), (0, 4));
        assert_eq!(light.at(0, 17, 0), (0, 9));
        assert_eq!(
            light.at(0, 0, 0),
            (0, 4),
            "the row above, held-back 2 unused"
        );
        assert_eq!(light.at(0, 40, 0), (0, 15), "above the highest kept layer");
        stored.set(5);
        assert!(!light.set_stored(stored).is_empty());
        assert_eq!(
            light.at(0, 0, 0),
            (0, 2),
            "kept now: takes what was held back"
        );
        assert_eq!(light.at(0, -16, 0), (0, 2));
    }

    #[test]
    fn set_writes_a_nibble_into_an_empty_section() {
        let mut light = ChunkLight::default().keep_all();
        light.set(3, 70, 5, 7, 15);
        assert_eq!(light.at(3, 70, 5), (7, 15));
        assert_eq!(light.at(4, 70, 5), (0, 0));
        light.set(3, 70, 5, 0, 0);
        assert_eq!(light.at(3, 70, 5), (0, 0));
    }
}
