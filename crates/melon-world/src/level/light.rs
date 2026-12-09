//! The client's own light engine (vanilla `LevelLightEngine` on the client).
//!
//! An edit relights as vanilla's engine does: a breadth-first pass takes
//! away the light that came through the block, a second spreads back in
//! what is left. Both run on a [`Window`] of dense 16³ copies of the
//! sections they reach, not on the chunk map: a step to a neighbour in the
//! same section is an index away, not a map lookup and a palette or nibble
//! read. A section comes in once, its levels through the SIMD nibble
//! unpack ([`crate::nibble_decode`]), its states, when a pass first asks,
//! through the SIMD palette decode ([`crate::section::Section::copy_to`]),
//! opacities from a per-state table; each one changed goes back once at the
//! end, packed by the SIMD nibble pack ([`crate::nibble_encode`]). The
//! passes themselves take one queue entry at a time, each step on what the
//! one before wrote: nothing there for lanes to share.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, LazyLock};

use pumpkin_data::BlockStateId;

use super::{Level, LoadedChunk, light_shape, sections_around};
use crate::chunk::{LIGHT_NIBBLES, LightSection};
use crate::section::BLOCKS_PER_SECTION;
use crate::{nibble_decode, nibble_encode};
use melon_core::math::{ChunkMap, SectionSet, section_coord};
use miraculix::cast::Cast;

#[cfg(test)]
mod reference;

/// The six neighbours, `(dx, dy, dz)`; index 0 is straight down.
const STEPS: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

/// [`props`]: how much light a state takes away (0 clear, 15 opaque).
const OPACITY: u8 = 0x0F;
/// [`props`]: the state's shape decides what light passes, not its
/// opacity alone (`useShapeForLightOcclusion`).
const SHAPED: u8 = 0x10;

fn props_of(state: u16) -> u8 {
    let opacity = BlockStateId::new(state).map_or(0, |id| id.to_state().opacity.min(15));
    opacity
        | if light_shape::uses_shape(state) {
            SHAPED
        } else {
            0
        }
}

static PROPS: LazyLock<Box<[u8]>> =
    LazyLock::new(|| (0..BlockStateId::COUNT).map(props_of).collect());

/// A state's [`OPACITY`] and [`SHAPED`]: from the table for vanilla
/// states, worked out for zip-mod states past it.
#[inline]
fn props(state: u16) -> u8 {
    PROPS
        .get(usize::from(state))
        .copied()
        .unwrap_or_else(|| props_of(state))
}

/// The block light a state gives off.
fn emission(state: u16) -> u8 {
    BlockStateId::new(state).map_or(0, |id| id.to_state().luminance)
}

/// `LightEngine.hasDifferentLightProperties`.
fn changes_light(old: u16, new: u16) -> bool {
    let (a, b) = (props(old), props(new));
    old != new && (a != b || emission(old) != emission(new) || (a | b) & SHAPED != 0)
}

/// [`Cached::light`]'s layers.
const BLOCK: usize = 0;
const SKY: usize = 1;

impl Level {
    /// Lights the world again after the block at `pos` went from `old` to `state`.
    pub(super) fn update_light(&mut self, pos: [i32; 3], old: u16, state: u16) -> SectionSet {
        if !changes_light(old, state) {
            return SectionSet::default();
        }
        #[cfg(test)]
        if reference::ON.get() {
            return reference::record(self.update_light_reference(pos, state));
        }
        let mut touched = SectionSet::default();
        let mut window = Window::new(self, pos, SCRATCH.take());
        window.relight(BLOCK, pos, emission(state), &mut touched);
        if self.has_skylight {
            window.relight(SKY, pos, 0, &mut touched);
        }
        let (writes, scratch) = window.finish();
        writes.apply(&mut self.chunks);
        SCRATCH.set(scratch);
        #[cfg(test)]
        let touched = reference::record(touched);
        touched
    }
}

/// Columns of the window on each side of the edited one: what light
/// moves in one edit (15 blocks) stays within the next column.
const REACH: i32 = 2;
const SIDE: usize = 2 * REACH as usize + 1;
/// [`STEPS`] as index offsets within a section.
const DELTAS: [isize; 6] = [-256, 256, -16, 16, -1, 1];

/// Where a block is, for a [`Window`].
#[derive(Clone, Copy)]
enum Near {
    /// Index `.1` of [`Window::cached`] entry `.0`, its layer read in.
    Cell(usize, usize),
    /// Above the column's top light section: open sky.
    Open,
    /// Below the column's lowest light section.
    Below,
    /// In a column not loaded (or past the window).
    Unloaded,
}

/// [`Window::index`] of a section not read in.
const NONE: u32 = u32::MAX;

/// A section read into the window.
struct Cached {
    column: usize,
    slot: usize,
    /// Whether the column keeps a layer here.
    stored: bool,
    /// Its block states, once [`Self::states_read`] says so.
    states: [u16; BLOCKS_PER_SECTION],
    states_read: bool,
    /// Block light and sky, unpacked, once [`Self::read`] says so.
    light: [[u8; BLOCKS_PER_SECTION]; 2],
    read: [bool; 2],
    dirty: [bool; 2],
}

impl Cached {
    fn boxed() -> Box<Self> {
        Box::new(Self {
            column: 0,
            slot: 0,
            stored: false,
            states: [0; BLOCKS_PER_SECTION],
            states_read: false,
            light: [[0; BLOCKS_PER_SECTION]; 2],
            read: [false; 2],
            dirty: [false; 2],
        })
    }
}

/// What one edit's passes keep between edits: the sections' buffers, the
/// queues and the shape occlusions worked out.
#[derive(Default)]
struct Scratch {
    spare: Vec<Box<Cached>>,
    index: Vec<u32>,
    darken: VecDeque<([i32; 3], Near, u8)>,
    brighten: VecDeque<([i32; 3], Near)>,
    occludes: HashMap<(u16, u16, u8), bool>,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

/// The sections around one edit, read in as the passes reach them.
struct Window<'a> {
    columns: [Option<&'a LoadedChunk>; SIDE * SIDE],
    /// Chunk coordinates of `columns[0]`.
    corner: (i32, i32),
    slots: usize,
    light_min_y: i32,
    light_max_y: i32,
    min_y: i32,
    has_skylight: bool,
    /// `column * slots + slot` to [`Self::cached`], or [`NONE`].
    index: Vec<u32>,
    cached: Vec<Box<Cached>>,
    /// Writes into sections without a layer, held back by the column and
    /// never read again (vanilla's engine has no such writes).
    queued: Vec<Queued<usize>>,
    scratch: Scratch,
}

/// A write into a section without a layer: its column (as `C`), layer,
/// position and level.
type Queued<C> = (C, usize, [i32; 3], u8);

/// A window's changes, for the chunk map once the window lets go of it.
struct Writes {
    layers: Vec<((i32, i32), usize, usize, LightSection)>,
    queued: Vec<Queued<(i32, i32)>>,
}

impl Writes {
    fn apply(self, chunks: &mut ChunkMap<LoadedChunk>) {
        for (key, layer, slot, data) in self.layers {
            if let Some(loaded) = chunks.get_mut(&key) {
                Arc::make_mut(&mut Arc::make_mut(&mut loaded.chunk).light).put_layer(
                    layer == SKY,
                    slot,
                    data,
                );
            }
        }
        for (key, layer, [x, y, z], value) in self.queued {
            if let Some(loaded) = chunks.get_mut(&key) {
                Arc::make_mut(&mut Arc::make_mut(&mut loaded.chunk).light).set_layer(
                    layer == SKY,
                    x,
                    y,
                    z,
                    value,
                );
            }
        }
    }
}

/// Index of `(x, y, z)` in a section: `y * 256 + z * 16 + x` as
/// [`LightSection::get`] reads.
#[inline]
fn local([x, y, z]: [i32; 3]) -> usize {
    ((y & 15) << 8 | (z & 15) << 4 | (x & 15)).wrapping_as::<usize>()
}

impl<'a> Window<'a> {
    fn new(level: &'a Level, pos: [i32; 3], mut scratch: Scratch) -> Self {
        let corner = (section_coord(pos[0]) - REACH, section_coord(pos[2]) - REACH);
        let mut columns = [None; SIDE * SIDE];
        for (i, column) in columns.iter_mut().enumerate() {
            let (dx, dz) = (
                (i / SIDE).wrapping_as::<i32>(),
                (i % SIDE).wrapping_as::<i32>(),
            );
            *column = level.chunks.get(&(corner.0 + dx, corner.1 + dz));
        }
        let slots = level.height.light_sections();
        let mut index = std::mem::take(&mut scratch.index);
        index.clear();
        index.resize(SIDE * SIDE * slots, NONE);
        Self {
            columns,
            corner,
            slots,
            light_min_y: level.height.light_min_y(),
            light_max_y: level.height.light_max_y(),
            min_y: level.height.min_y,
            has_skylight: level.has_skylight,
            index,
            cached: Vec::new(),
            queued: Vec::new(),
            scratch,
        }
    }

    /// The loaded column holding `(x, z)` within the window.
    #[inline]
    fn column(&self, x: i32, z: i32) -> Option<(usize, &'a LoadedChunk)> {
        let dx = usize::try_from(section_coord(x) - self.corner.0).ok()?;
        let dz = usize::try_from(section_coord(z) - self.corner.1).ok()?;
        if dx >= SIDE || dz >= SIDE {
            return None;
        }
        let column = dx * SIDE + dz;
        Some((column, self.columns[column]?))
    }

    /// The light section holding `y`.
    #[inline]
    fn slot(&self, y: i32) -> Option<usize> {
        usize::try_from((y - self.light_min_y) >> 4)
            .ok()
            .filter(|&slot| slot < self.slots)
    }

    /// Section `slot` of `column` read in (its `layer`), as an
    /// index into [`Self::cached`].
    fn section(&mut self, column: usize, slot: usize, layer: usize) -> usize {
        let at = column * self.slots + slot;
        let i = match self.index[at] {
            NONE => self.read_section(column, slot),
            i => i.wrapping_as::<usize>(),
        };
        if !self.cached[i].read[layer] {
            self.read_light(i, layer);
        }
        i
    }

    fn read_section(&mut self, column: usize, slot: usize) -> usize {
        let mut fresh = self.scratch.spare.pop().unwrap_or_else(Cached::boxed);
        fresh.column = column;
        fresh.slot = slot;
        fresh.read = [false; 2];
        fresh.dirty = [false; 2];
        fresh.states_read = false;
        fresh.stored =
            self.columns[column].is_some_and(|loaded| loaded.chunk.light.stored().get(slot));
        let i = self.cached.len();
        self.cached.push(fresh);
        self.index[column * self.slots + slot] = i.wrapping_as::<u32>();
        i
    }

    /// Entry `i`'s block states, through the SIMD palette decode; air in
    /// the padding sections (light section `slot` is world section `slot - 1`).
    fn read_states(&mut self, i: usize) {
        let cached = &mut self.cached[i];
        let section = self.columns[cached.column].and_then(|loaded| {
            cached
                .slot
                .checked_sub(1)
                .and_then(|s| loaded.chunk.sections.get(s))
        });
        match section {
            None => cached.states.fill(0),
            Some(section) => section.copy_to(&mut cached.states),
        }
        cached.states_read = true;
    }

    fn read_light(&mut self, i: usize, layer: usize) {
        let (column, slot) = (self.cached[i].column, self.cached[i].slot);
        let Some(loaded) = self.columns[column] else {
            return;
        };
        let light = &loaded.chunk.light;
        let stored = light.stored();
        // A section without a layer reads the lowest row of the kept one
        // above, which this window may have changed since: its copy then.
        let above = if layer == SKY && !stored.get(slot) {
            (slot + 1..self.slots)
                .find(|&s| stored.get(s))
                .map(|s| self.index[column * self.slots + s])
                .filter(|&s| s != NONE && self.cached[s.wrapping_as::<usize>()].read[SKY])
        } else {
            None
        };
        let mut row = [0u8; 256];
        if let Some(source) = above {
            row.copy_from_slice(&self.cached[source.wrapping_as::<usize>()].light[SKY][..256]);
        }
        let cached = &mut self.cached[i];
        let out = &mut cached.light[layer];
        if above.is_some() {
            out.as_chunks_mut::<256>().0.fill(row);
        } else {
            let layers = if layer == SKY {
                light.sky_layers()
            } else {
                light.block_layers()
            };
            match &layers[slot] {
                LightSection::Empty => out.fill(0),
                LightSection::Uniform(level) => out.fill(*level),
                LightSection::Data(data) => nibble_decode::unpack(data, out),
            }
        }
        cached.read[layer] = true;
    }

    /// Where `pos` is: the slow way, through its column and section.
    fn locate(&mut self, layer: usize, [x, y, z]: [i32; 3]) -> Near {
        let Some((column, _)) = self.column(x, z) else {
            return Near::Unloaded;
        };
        if y >= self.light_max_y {
            return Near::Open;
        }
        match self.slot(y) {
            Some(slot) => Near::Cell(self.section(column, slot, layer), local([x, y, z])),
            None => Near::Below,
        }
    }

    /// The neighbour of `here` (at `pos`) by step `dir`: within the same
    /// section an index away, else [`Self::locate`].
    #[inline]
    fn near(&mut self, layer: usize, pos: [i32; 3], here: Near, dir: usize) -> Near {
        if let Near::Cell(i, at) = here {
            let inside = match dir {
                0 => at >= 256,
                1 => at < BLOCKS_PER_SECTION - 256,
                2 => at & 0xF0 != 0,
                3 => at & 0xF0 != 0xF0,
                4 => at & 15 != 0,
                _ => at & 15 != 15,
            };
            if inside {
                return Near::Cell(i, at.wrapping_add_signed(DELTAS[dir]));
            }
        }
        self.locate(layer, add(pos, STEPS[dir]))
    }

    /// The light at `near`, `None` where vanilla's engine has none (an
    /// unloaded column, below the world).
    #[inline]
    fn light(&self, layer: usize, near: Near) -> Option<u8> {
        match near {
            Near::Cell(i, at) => Some(self.cached[i].light[layer][at]),
            Near::Open => Some(if layer == SKY && self.has_skylight {
                15
            } else {
                0
            }),
            Near::Below | Near::Unloaded => None,
        }
    }

    /// The state and [`props`] at `near`; air outside the world.
    #[inline]
    fn block(&mut self, near: Near) -> (u16, u8) {
        let Near::Cell(i, at) = near else {
            return (0, props(0));
        };
        if !self.cached[i].states_read {
            self.read_states(i);
        }
        let state = self.cached[i].states[at];
        (state, props(state))
    }

    /// Whether light at `near` is stored (and so can change): vanilla's
    /// engine only writes into the sections it keeps a layer for.
    #[inline]
    fn settable(&self, near: Near) -> bool {
        matches!(near, Near::Cell(i, _) if self.cached[i].stored)
    }

    /// `LightEngine.shapeOccludes` for light going from `from` by step `i`
    /// into `to`, each with its [`props`].
    fn occludes(&mut self, (from, a): (u16, u8), (to, b): (u16, u8), i: usize) -> bool {
        if (a | b) & SHAPED == 0 {
            return false;
        }
        *self
            .scratch
            .occludes
            .entry((from, to, i.wrapping_as::<u8>()))
            .or_insert_with(|| light_shape::occludes(from, to, STEPS[i]))
    }

    /// Writes `value` at `near` (at `pos`), as `setStoredLevel`, and notes
    /// the sections whose meshes read it.
    fn set(
        &mut self,
        layer: usize,
        pos @ [x, _, z]: [i32; 3],
        near: Near,
        value: u8,
        touched: &mut SectionSet,
    ) {
        let (i, at) = match near {
            Near::Cell(i, at) => (i, at),
            // The column has no layer there: nothing changes, but the
            // sections are told all the same, as vanilla's engine would.
            Near::Open | Near::Below => {
                sections_around(pos, self.min_y, touched);
                return;
            }
            Near::Unloaded => return,
        };
        if self.cached[i].light[layer][at] == value {
            return;
        }
        sections_around(pos, self.min_y, touched);
        let (column, slot) = (self.cached[i].column, self.cached[i].slot);
        let Some(loaded) = self.columns[column] else {
            return;
        };
        let light = &loaded.chunk.light;
        if layer == SKY && !light.has_skylight() {
            return;
        }
        if !self.cached[i].stored {
            self.queued.push((column, layer, pos, value));
            return;
        }
        let cached = &mut self.cached[i];
        cached.light[layer][at] = value;
        cached.dirty[layer] = true;
        if layer != SKY || at >= 256 {
            return;
        }
        // The sections without a layer below read this lowest row all through.
        let stored = light.stored();
        let mut under = slot;
        while under > 0 && !stored.get(under - 1) {
            under -= 1;
            let below = self.index[column * self.slots + under];
            if below != NONE {
                let cached = &mut self.cached[below.wrapping_as::<usize>()];
                if cached.read[SKY] {
                    for row in cached.light[SKY].as_chunks_mut::<256>().0 {
                        row[at] = value;
                    }
                }
            }
            let bottom = self.light_min_y + under.wrapping_as::<i32>() * 16;
            sections_around([x, bottom, z], self.min_y, touched);
            sections_around([x, bottom + 15, z], self.min_y, touched);
        }
    }

    /// One layer: takes away the light that came through `pos`, gives
    /// `pos` `source` and spreads back in what is left.
    fn relight(&mut self, layer: usize, pos: [i32; 3], source: u8, touched: &mut SectionSet) {
        let start = self.locate(layer, pos);
        let Some(old) = self.light(layer, start) else {
            return;
        };
        let sky = layer == SKY;
        let mut darken = std::mem::take(&mut self.scratch.darken);
        let mut brighten = std::mem::take(&mut self.scratch.brighten);
        darken.clear();
        brighten.clear();
        self.set(layer, pos, start, 0, touched);
        darken.push_back((pos, start, old));

        while let Some((at, here, level)) = darken.pop_front() {
            for (i, step) in STEPS.iter().enumerate() {
                let next = add(at, *step);
                let near = self.near(layer, at, here, i);
                let Some(there) = self.light(layer, near) else {
                    continue;
                };
                if there == 0 {
                    continue;
                }
                let fed_by_us = there < level || (sky && i == 0 && level == 15 && there == 15);
                if fed_by_us && self.settable(near) {
                    self.set(layer, next, near, 0, touched);
                    darken.push_back((next, near, there));
                } else {
                    brighten.push_back((next, near));
                }
            }
        }

        if source > 0 {
            self.set(layer, pos, start, source, touched);
            brighten.push_back((pos, start));
        }
        for (i, step) in STEPS.iter().enumerate() {
            let near = self.near(layer, pos, start, i);
            if self.light(layer, near).is_some_and(|level| level > 0) {
                brighten.push_back((add(pos, *step), near));
            }
        }

        while let Some((at, here)) = brighten.pop_front() {
            let Some(level) = self.light(layer, here) else {
                continue;
            };
            if level <= 1 {
                continue;
            }
            let from = self.block(here);
            for (i, step) in STEPS.iter().enumerate() {
                let near = self.near(layer, at, here, i);
                if !self.settable(near) {
                    continue;
                }
                let Some(there) = self.light(layer, near) else {
                    continue;
                };
                let to = self.block(near);
                let opacity = to.1 & OPACITY;
                let arriving = if sky && i == 0 && level == 15 && opacity == 0 {
                    15
                } else {
                    level.saturating_sub(opacity.max(1))
                };
                if arriving > there && !self.occludes(from, to, i) {
                    let next = add(at, *step);
                    self.set(layer, next, near, arriving, touched);
                    brighten.push_back((next, near));
                }
            }
        }
        self.scratch.darken = darken;
        self.scratch.brighten = brighten;
    }

    /// The changed layers packed for their columns, and the scratch back.
    fn finish(self) -> (Writes, Scratch) {
        let Self {
            columns,
            corner,
            mut index,
            cached,
            queued,
            mut scratch,
            ..
        } = self;
        let key = |column: usize| {
            (
                corner.0 + (column / SIDE).wrapping_as::<i32>(),
                corner.1 + (column % SIDE).wrapping_as::<i32>(),
            )
        };
        let mut layers = Vec::new();
        let mut packed = [0u8; LIGHT_NIBBLES];
        for section in cached {
            for layer in [BLOCK, SKY] {
                if section.dirty[layer] && columns[section.column].is_some() {
                    nibble_encode::pack(&section.light[layer], &mut packed);
                    layers.push((
                        key(section.column),
                        layer,
                        section.slot,
                        LightSection::from_bytes(&packed),
                    ));
                }
            }
            scratch.spare.push(section);
        }
        let queued = queued
            .into_iter()
            .map(|(column, layer, pos, value)| (key(column), layer, pos, value))
            .collect();
        index.clear();
        scratch.index = index;
        // Bounded: only pairs with a shaped block go in.
        if scratch.occludes.len() > 1 << 16 {
            scratch.occludes.clear();
        }
        (Writes { layers, queued }, scratch)
    }
}

fn add([x, y, z]: [i32; 3], [dx, dy, dz]: [i32; 3]) -> [i32; 3] {
    [x + dx, y + dy, z + dz]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chunk::{Chunk, ChunkLight, Section};
    use crate::dimension::Height;
    use crate::section::BLOCKS_PER_SECTION;

    const STONE: u16 = 1;

    /// Air over a stone floor at Y 63, lit as the server would.
    fn flat_world() -> Level {
        let mut level = Level::default();
        let min_y = Height::OVERWORLD.min_y;
        for cx in -1..=1 {
            for cz in -1..=1 {
                let mut sections: Vec<Section> = (0..24).map(|_| Section::empty()).collect();
                let mut light = ChunkLight::default();
                for y in min_y..Height::OVERWORLD.light_max_y() {
                    for z in 0..16 {
                        for x in 0..16 {
                            if (min_y..64).contains(&y) {
                                let s = ((y - min_y) / 16).wrapping_as::<usize>();
                                sections[s].set(Section::index_of_block(x, y, z), STONE);
                                light.set_layer(true, x, y, z, 0);
                            } else {
                                light.set_layer(true, x, y, z, 15);
                            }
                        }
                    }
                }
                level.insert(Chunk::new(cx, cz, sections).with_light(light));
            }
        }
        level
    }

    fn sky(level: &Level, pos: [i32; 3]) -> u8 {
        level.light(true, pos).unwrap()
    }

    /// The states the edits pick from: air most, and each kind of light
    /// rule (opaque, clear, a source, dampening, a shape).
    fn palette() -> Vec<u16> {
        let state = |block: &pumpkin_data::Block| block.default_state.id.as_u16();
        let slab = |kind: &str| {
            pumpkin_data::Block::STONE_SLAB
                .states
                .iter()
                .map(|s| s.id.as_u16())
                .find(|&s| crate::particle::client::prop(s, "type").as_deref() == Some(kind))
                .unwrap()
        };
        vec![
            0,
            0,
            0,
            0,
            STONE,
            STONE,
            state(&pumpkin_data::Block::GLASS),
            state(&pumpkin_data::Block::GLOWSTONE),
            state(&pumpkin_data::Block::TORCH),
            state(&pumpkin_data::Block::WATER),
            state(&pumpkin_data::Block::OAK_LEAVES),
            state(&pumpkin_data::Block::OAK_STAIRS),
            slab("bottom"),
            slab("top"),
        ]
    }

    /// Every column's levels (both layers, as reads see them) and which
    /// sections keep a layer.
    /// Whether both levels' columns read the same light and keep layers
    /// in the same sections.
    fn same_light(a: &Level, b: &Level) -> bool {
        snapshot(a) == snapshot(b)
    }

    type Edits = Vec<([i32; 3], u16)>;

    type Snapshot = Vec<((i32, i32), u8, Vec<[u8; BLOCKS_PER_SECTION]>)>;

    fn snapshot(level: &Level) -> Snapshot {
        let mut out: Vec<_> = level
            .chunks
            .iter()
            .map(|(&key, loaded)| {
                let light = &loaded.chunk.light;
                let stored = light.stored();
                let flags = (0..light.sky_layers().len()).fold(0u8, |acc, i| {
                    acc.wrapping_add(u8::from(stored.get(i)) << (i % 8))
                });
                let levels = light
                    .block_layers()
                    .iter()
                    .chain(light.sky_layers())
                    .map(|layer| {
                        let mut out = [0u8; BLOCKS_PER_SECTION];
                        match layer {
                            LightSection::Empty => {}
                            LightSection::Uniform(level) => out.fill(*level),
                            LightSection::Data(data) => nibble_decode::unpack(data, &mut out),
                        }
                        out
                    })
                    .collect();
                (key, flags, levels)
            })
            .collect();
        out.sort_by_key(|(key, ..)| *key);
        out
    }

    #[test]
    fn the_window_lights_as_the_reference_engine() {
        use melon_core::util::xorshift::XorShift;
        let palette = palette();
        let (mut fast, mut slow) = (flat_world(), flat_world());
        let mut noise = XorShift(0x2545_F491_4F6C_DD1D);
        let mut pick = |n: u64| noise.next_u64() % n;
        let both = |fast: &mut Level, slow: &mut Level, pos: [i32; 3], state: u16| {
            reference::ON.set(true);
            slow.set_block(pos, state, false);
            let want = reference::LAST.take();
            reference::ON.set(false);
            fast.set_block(pos, state, false);
            let got = reference::LAST.take();
            assert_eq!(got, want, "touched sections after setting {pos:?}");
        };
        // A roof with a hole high above the sections that keep no layer:
        // closing it darkens their source row across many columns.
        for x in 2..13 {
            for z in 2..13 {
                if (x, z) != (7, 7) {
                    both(&mut fast, &mut slow, [x, 128, z], STONE);
                }
            }
        }
        assert!(same_light(&fast, &slow), "light under the roof");
        both(&mut fast, &mut slow, [7, 128, 7], STONE);
        assert!(same_light(&fast, &slow), "light once the hole is closed");
        both(&mut fast, &mut slow, [7, 128, 7], 0);
        assert!(same_light(&fast, &slow), "light once it is open again");
        for step in 0..600 {
            // Mostly in a 12³ box at the chunk corner on the ground, a
            // quarter high up: there a block makes the sections around it
            // keep a layer, over sections without one that read its lowest row.
            let y = if pick(4) == 0 {
                110 + pick(40)
            } else {
                56 + pick(12)
            };
            let pos = [
                pick(12).wrapping_as::<i32>() + 10,
                y.wrapping_as::<i32>(),
                pick(12).wrapping_as::<i32>() + 10,
            ];
            let state = palette[pick(palette.len() as u64).wrapping_as::<usize>()];
            both(&mut fast, &mut slow, pos, state);
            if step % 25 == 24 {
                assert!(same_light(&fast, &slow), "light after edit {step}");
            }
        }
        assert!(same_light(&fast, &slow));
    }

    /// `cargo test --release -p melon-world -- --ignored --nocapture light_timing`
    #[test]
    #[ignore = "a timing, not a check"]
    fn light_timing() {
        let torch = pumpkin_data::Block::TORCH.default_state.id.as_u16();
        let roof: Vec<_> = (0..16)
            .flat_map(|x| (0..16).map(move |z| ([x, 72, z], STONE)))
            .filter(|&([x, _, z], _)| (x, z) != (8, 8))
            .collect();
        let scenarios: [(&str, Edits, Edits); 4] = [
            (
                "torch on, off",
                vec![],
                vec![([8, 64, 8], torch), ([8, 64, 8], 0)],
            ),
            (
                "shaft dug, covered",
                vec![],
                (50..64)
                    .rev()
                    .map(|y| ([8, y, 8], 0))
                    .chain([([8, 64, 8], STONE), ([8, 64, 8], 0)])
                    .chain((50..64).map(|y| ([8, y, 8], STONE)))
                    .collect(),
            ),
            (
                "stone on, off in the open",
                vec![],
                vec![([8, 70, 8], STONE), ([8, 70, 8], 0)],
            ),
            (
                "hole in a roof shut, opened",
                roof,
                vec![([8, 72, 8], STONE), ([8, 72, 8], 0)],
            ),
        ];
        for (name, setup, edits) in scenarios {
            for on in [true, false] {
                let mut level = flat_world();
                for &(pos, state) in &setup {
                    level.set_block(pos, state, false);
                }
                reference::ON.set(on);
                let rounds = std::env::var("LIGHT_ROUNDS")
                    .ok()
                    .and_then(|r| r.parse().ok())
                    .unwrap_or(200);
                let start = std::time::Instant::now();
                for _ in 0..rounds {
                    for &(pos, state) in &edits {
                        level.set_block(pos, state, false);
                    }
                }
                let per = start.elapsed() / (rounds * edits.len()).wrapping_as::<u32>();
                let engine = if on { "reference" } else { "window" };
                println!("{name:28} {engine:10} {per:>10.2?} an edit");
            }
        }
        reference::ON.set(false);
    }

    #[test]
    fn digging_a_shaft_lets_sky_light_down() {
        let mut level = flat_world();
        for y in (50..64).rev() {
            level.set_block([8, y, 8], 0, false);
        }
        assert_eq!(sky(&level, [8, 50, 8]), 15);
        level.set_block([9, 50, 8], 0, false);
        assert_eq!(sky(&level, [9, 50, 8]), 14);
    }

    #[test]
    fn a_bottom_slab_over_a_shaft_shades_it_by_its_shape() {
        let mut level = flat_world();
        for y in (56..64).rev() {
            level.set_block([8, y, 8], 0, false);
        }
        assert_eq!(sky(&level, [8, 57, 8]), 15);
        let slab = pumpkin_data::Block::STONE_SLAB
            .states
            .iter()
            .map(|s| s.id.as_u16())
            .find(|&s| {
                let prop = |key| crate::particle::client::prop(s, key);
                prop("type").as_deref() == Some("bottom")
                    && prop("waterlogged").as_deref() == Some("false")
            })
            .unwrap();
        level.set_block([8, 63, 8], slab, false);
        assert_eq!(sky(&level, [8, 63, 8]), 15, "its open top takes the sky");
        assert_eq!(sky(&level, [8, 57, 8]), 0, "its full bottom keeps it out");
    }

    #[test]
    fn covering_a_shaft_darkens_it() {
        let mut level = flat_world();
        for y in (50..64).rev() {
            level.set_block([8, y, 8], 0, false);
        }
        level.set_block([8, 64, 8], STONE, false);
        assert_eq!(sky(&level, [8, 63, 8]), 0);
        assert_eq!(sky(&level, [8, 50, 8]), 0);
    }

    #[test]
    fn a_torch_lights_its_surroundings_and_takes_it_back() {
        let mut level = flat_world();
        let torch = pumpkin_data::Block::TORCH.default_state.id.as_u16();
        level.set_block([8, 64, 8], torch, false);
        assert_eq!(level.light(false, [8, 64, 8]), Some(14));
        assert_eq!(level.light(false, [10, 64, 8]), Some(12));
        level.set_block([8, 64, 8], 0, false);
        assert_eq!(level.light(false, [8, 64, 8]), Some(0));
        assert_eq!(level.light(false, [10, 64, 8]), Some(0));
    }

    #[test]
    fn light_crosses_chunk_borders() {
        let mut level = flat_world();
        let torch = pumpkin_data::Block::TORCH.default_state.id.as_u16();
        level.set_block([15, 64, 8], torch, false);
        assert_eq!(level.light(false, [17, 64, 8]), Some(12));
    }
}
