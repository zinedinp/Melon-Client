//! The engine before [`super::Window`]: the same passes, each step a chunk
//! map lookup and a nibble or palette read, each write straight into the
//! column. Kept for the tests, as what the window must match exactly.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Arc;

use super::{STEPS, add, emission};
use crate::level::{Level, light_shape, sections_around};
use melon_core::math::{SectionSet, section_coord};
use miraculix::cast::Cast;

thread_local! {
    /// Whether this thread's edits relight with the reference engine.
    pub(in crate::level) static ON: Cell<bool> = const { Cell::new(false) };
    /// The sections the last edit's light touched.
    pub(in crate::level) static LAST: RefCell<Option<SectionSet>> = const { RefCell::new(None) };
}

pub(super) fn record(touched: SectionSet) -> SectionSet {
    LAST.set(Some(touched.clone()));
    touched
}

fn opacity(state: u16) -> u8 {
    pumpkin_data::BlockStateId::new(state).map_or(0, |id| id.to_state().opacity)
}

impl Level {
    pub(super) fn update_light_reference(&mut self, pos: [i32; 3], state: u16) -> SectionSet {
        let mut touched = SectionSet::default();
        self.update_layer(false, pos, emission(state), &mut touched);
        if self.has_skylight {
            self.update_layer(true, pos, 0, &mut touched);
        }
        touched
    }

    fn update_layer(&mut self, sky: bool, pos: [i32; 3], source: u8, touched: &mut SectionSet) {
        let Some(old) = self.light(sky, pos) else {
            return;
        };
        let mut darken = VecDeque::new();
        let mut brighten = VecDeque::new();
        self.set_light(sky, pos, 0, touched);
        darken.push_back((pos, old));

        while let Some((at, level)) = darken.pop_front() {
            for (i, step) in STEPS.iter().enumerate() {
                let next = add(at, *step);
                let Some(there) = self.light(sky, next) else {
                    continue;
                };
                if there == 0 {
                    continue;
                }
                let fed_by_us = there < level || (sky && i == 0 && level == 15 && there == 15);
                if fed_by_us && self.settable(next) {
                    self.set_light(sky, next, 0, touched);
                    darken.push_back((next, there));
                } else {
                    brighten.push_back(next);
                }
            }
        }

        if source > 0 {
            self.set_light(sky, pos, source, touched);
            brighten.push_back(pos);
        }
        for step in STEPS {
            let next = add(pos, step);
            if self.light(sky, next).is_some_and(|level| level > 0) {
                brighten.push_back(next);
            }
        }

        while let Some(at) = brighten.pop_front() {
            let Some(level) = self.light(sky, at) else {
                continue;
            };
            if level <= 1 {
                continue;
            }
            let from = self.block_state(at[0], at[1], at[2]).unwrap_or(0);
            for (i, step) in STEPS.iter().enumerate() {
                let next = add(at, *step);
                if !self.settable(next) {
                    continue;
                }
                let Some(there) = self.light(sky, next) else {
                    continue;
                };
                let block = self.block_state(next[0], next[1], next[2]).unwrap_or(0);
                let opacity = opacity(block);
                let arriving = if sky && i == 0 && level == 15 && opacity == 0 {
                    15
                } else {
                    level.saturating_sub(opacity.max(1))
                };
                if arriving > there && !light_shape::exact::occludes(from, block, *step) {
                    self.set_light(sky, next, arriving, touched);
                    brighten.push_back(next);
                }
            }
        }
    }

    /// The light at `pos`.
    pub(in crate::level) fn light(&self, sky: bool, [x, y, z]: [i32; 3]) -> Option<u8> {
        let loaded = self.chunks.get(&(section_coord(x), section_coord(z)))?;
        if y >= self.height.light_max_y() {
            return Some(if sky && self.has_skylight { 15 } else { 0 });
        }
        loaded.chunk.light.layer_at(sky, x, y, z)
    }

    fn settable(&self, [x, y, z]: [i32; 3]) -> bool {
        (self.height.light_min_y()..self.height.light_max_y()).contains(&y)
            && self
                .chunks
                .get(&(section_coord(x), section_coord(z)))
                .is_some_and(|loaded| loaded.chunk.light.stored_at(y))
    }

    fn set_light(&mut self, sky: bool, [x, y, z]: [i32; 3], value: u8, touched: &mut SectionSet) {
        let key = (section_coord(x), section_coord(z));
        let Some(loaded) = self.chunks.get_mut(&key) else {
            return;
        };
        if loaded.chunk.light.layer_at(sky, x, y, z) == Some(value) {
            return;
        }
        let below = Arc::make_mut(&mut Arc::make_mut(&mut loaded.chunk).light)
            .set_layer(sky, x, y, z, value);
        sections_around([x, y, z], self.height.min_y, touched);
        let light_min_y = self.height.light_min_y();
        for slot in below.iter_down() {
            let bottom = light_min_y + slot.wrapping_as::<i32>() * 16;
            sections_around([x, bottom, z], self.height.min_y, touched);
            sections_around([x, bottom + 15, z], self.height.min_y, touched);
        }
    }
}
