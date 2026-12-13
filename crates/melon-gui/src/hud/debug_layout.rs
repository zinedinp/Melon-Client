//! The F3 overlay's layout since 26.4: entries add lines, facts and
//! custom renderers to titled, coloured groups (vanilla `DebugGroup`,
//! `DebugGroups`, `DebugFact`, `DebugGroupContents`, `DebugCustomRenderer`),
//! and the groups fill two columns, each staying in the column it was in
//! last frame while there is room (`DebugColumn`,
//! `DebugScreenOverlay.extractRenderState`).

use std::fmt::Display;

use crate::text::font::Font;
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;
use melon_core::math::argb;
use miraculix::cast::Cast;

/// `font.lineHeight`.
const LINE_HEIGHT: f32 = 9.0;
/// `DebugColumn.MARGIN_TOP`.
const MARGIN_TOP: f32 = 2.0;
/// `DebugGroupContents.MARGIN_LEFT`, `MARGIN_RIGHT`.
const MARGIN: f32 = 3.0;
/// `DebugGroupContents.TITLE_LEFT_PADDING`.
const TITLE_PADDING: f32 = 3.0;
/// `DebugGroupContents.FACT_NAME_VALUE_PADDING`.
const FACT_PADDING: f32 = 5.0;
/// `graphics.fill(..., -1875890128)`: behind a group's title.
const TITLE_BACKGROUND: u32 = 0x9030_3030;
/// `graphics.fill(..., -1873784752)`: behind a group's body.
const BACKGROUND: u32 = 0x9050_5050;
/// `-1`: a title, and a fact's values.
const WHITE: u32 = 0xFFFF_FFFF;
/// `-2039584`: lines and fact names.
const TEXT: u32 = 0xFFE0_E0E0;
/// `-3092272`: a fact's text between its values.
const FACT_TEXT: u32 = 0xFFD0_D0D0;

/// `DebugColumn.Side`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// `DebugGroup`: a block of the overlay, with its title (none: no title
/// bar), the colour of its edge and the column it would rather be in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebugGroup {
    /// Tells groups apart from frame to frame (vanilla compares instances).
    pub id: &'static str,
    pub title: &'static str,
    /// RGB.
    pub accent: Option<u32>,
    pub column: Option<Side>,
}

impl DebugGroup {
    /// `DebugGroup.Builder.titled`; [`Self::titleless`] for none.
    #[must_use]
    pub const fn titled(id: &'static str, title: &'static str) -> Self {
        Self {
            id,
            title,
            accent: None,
            column: None,
        }
    }

    #[must_use]
    pub const fn titleless(id: &'static str) -> Self {
        Self::titled(id, "")
    }

    /// `withAccentColor`.
    #[must_use]
    pub const fn accent(self, rgb: u32) -> Self {
        Self {
            accent: Some(rgb),
            ..self
        }
    }

    /// `withPreferredColumn`.
    #[must_use]
    pub const fn column(self, side: Side) -> Self {
        Self {
            column: Some(side),
            ..self
        }
    }
}

/// `DebugGroups`, then Melon's own.
pub mod groups {
    use super::{DebugGroup, Side};

    pub const HELP: DebugGroup = DebugGroup::titled("help", "Help");
    pub const MISC: DebugGroup = DebugGroup::titleless("misc");
    pub const PRIORITY: DebugGroup = DebugGroup::titleless("priority");
    pub const LIGHT: DebugGroup = DebugGroup::titled("light", "Light").accent(0xFF_FF00);
    pub const LOOKING_AT_BLOCK: DebugGroup =
        DebugGroup::titled("looking_at_block", "Looking At Block").accent(0xCC_00FF);
    pub const LOOKING_AT_FLUID: DebugGroup =
        DebugGroup::titled("looking_at_fluid", "Looking At Fluid").accent(0xFF_CC00);
    pub const LOOKING_AT_ENTITY: DebugGroup =
        DebugGroup::titled("looking_at_entity", "Looking At Entity").accent(0x00_FFCC);
    pub const MEMORY: DebugGroup = DebugGroup::titled("memory", "Memory")
        .accent(0xFF_9800)
        .column(Side::Right);
    pub const POSITION: DebugGroup = DebugGroup::titled("position", "Position")
        .accent(0xFF_FFFF)
        .column(Side::Left);
    pub const CHUNK_RENDERING: DebugGroup =
        DebugGroup::titled("chunk_rendering", "Chunk Rendering").accent(0xF0_B0A0);
    pub const PERFORMANCE_IMPACTORS: DebugGroup =
        DebugGroup::titled("performance_impactors", "Performance Impactors")
            .accent(0x00_FF00)
            .column(Side::Right);
    pub const SYSTEM_SPECS: DebugGroup = DebugGroup::titled("system_specs", "System Specs")
        .accent(0xFF_0000)
        .column(Side::Right);
    pub const HEIGHTMAP: DebugGroup =
        DebugGroup::titled("heightmap", "Heightmap").accent(0x00_AAFF);
    pub const CHUNK_GENERATION: DebugGroup =
        DebugGroup::titled("chunk_generation", "Chunk Generation").accent(0x99_FFAA);
    pub const SPAWN_COUNTS: DebugGroup =
        DebugGroup::titled("spawn_counts", "Entity Spawn Counts").accent(0xFF_4444);

    /// Melon's: the frame's time in short, every CPU phase, the GPU's
    /// passes, and the connection, sound and threads.
    pub const FRAME: DebugGroup = DebugGroup::titled("melon:frame", "Frame").accent(0x55_FFFF);
    pub const CPU_PHASES: DebugGroup =
        DebugGroup::titled("melon:cpu_phases", "CPU Phases").accent(0x55_55FF);
    pub const GPU_PASSES: DebugGroup =
        DebugGroup::titled("melon:gpu_passes", "GPU Passes").accent(0xFF_55FF);
    pub const SUBSYSTEMS: DebugGroup =
        DebugGroup::titled("melon:subsystems", "Subsystems").accent(0xAA_AAAA);
}

/// How a piece of a [`Fact`] is coloured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// `DebugFact.text`: the fact's own grey.
    Text,
    /// `DebugFact.value`: white.
    Value,
    /// A literal with its own ARGB colour (`withColor`).
    Argb(u32),
}

/// `Component.literal("true").withColor(-16711936)`.
pub const TRUE_GREEN: u32 = 0xFF00_FF00;
/// `-65536`: `false`, and a GPU over 100 %.
pub const FALSE_RED: u32 = 0xFFFF_0000;

/// `DebugFact`: the value side of a `name: value` row, in pieces.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    spans: Vec<(Tone, String)>,
}

impl Fact {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A fact that is one value.
    #[must_use]
    pub fn of(value: impl Display) -> Self {
        Self::new().value(value)
    }

    #[must_use]
    pub fn text(self, text: impl Display) -> Self {
        self.span(Tone::Text, text)
    }

    #[must_use]
    pub fn value(self, value: impl Display) -> Self {
        self.span(Tone::Value, value)
    }

    #[must_use]
    pub fn colored(self, text: impl Display, argb: u32) -> Self {
        self.span(Tone::Argb(argb), text)
    }

    fn span(mut self, tone: Tone, text: impl Display) -> Self {
        self.spans.push((tone, text.to_string()));
        self
    }

    #[must_use]
    pub fn spans(&self) -> &[(Tone, String)] {
        &self.spans
    }

    /// Without its colours, as the text reads.
    #[must_use]
    pub fn plain(&self) -> String {
        self.spans.iter().map(|(_, s)| s.as_str()).collect()
    }

    fn width(&self, font: &Font) -> f32 {
        self.spans.iter().map(|(_, s)| font.text_width(s)).sum()
    }
}

/// A fact with its name.
pub type NamedFact = (String, Fact);

/// `DebugCustomRenderer`: drawn under a group's lines.
#[derive(Clone, Debug, PartialEq)]
pub enum Custom {
    /// `DebugEntryLightmapTexture`: the lightmap, ARGB, `[sky][block]`,
    /// drawn 64 × 64 with full sky light at the top.
    Lightmap(Box<[u32; 256]>),
    /// `DebugEntryChunkSectionStatus`: a cell per chunk column around the
    /// camera.
    SectionGrid(SectionGrid),
}

/// `DebugEntryChunkSectionStatus`'s 3 px cells, 5 px apart.
const CELL: f32 = 3.0;
const CELL_STEP: f32 = 5.0;

/// The columns `radius` chunks around the camera, `z` rows of `x`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SectionGrid {
    pub radius: u32,
    pub cells: Vec<GridCell>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridCell {
    /// ARGB.
    pub color: u32,
    /// A section of it was drawn this frame: a white outline.
    pub visible: bool,
}

impl SectionGrid {
    /// `getColorForSection`: green meshed, yellow being built, red not
    /// there or empty, pink without light, black otherwise.
    pub const MESHED: u32 = 0xFF00_FF00;
    pub const PENDING: u32 = 0xFFFF_FF00;
    pub const MISSING: u32 = 0xFFFF_0000;
    pub const UNLIT: u32 = 0xFFFF_CCCC;
    pub const EMPTY: u32 = 0xFF00_0000;

    #[must_use]
    pub fn diameter(&self) -> u32 {
        self.radius * 2 + 1
    }
}

impl Custom {
    fn height(&self) -> f32 {
        match self {
            Custom::Lightmap(_) => 64.0,
            Custom::SectionGrid(grid) => grid.diameter().nearest_as::<f32>() * CELL_STEP - 2.0,
        }
    }

    /// `width(groupWidth)`: both are square, whatever the group's width.
    fn width(&self) -> f32 {
        self.height()
    }

    fn draw(&self, paint: &mut Paint<'_>, left: f32, top: f32) {
        match self {
            Custom::Lightmap(texels) => {
                // `blit(..., 0.0F, 1.0F, 1.0F, 0.0F)`: upside down, sky 15 on top.
                for (sky, row) in texels.as_chunks::<16>().0.iter().enumerate() {
                    let y = top + (15 - sky).nearest_as::<f32>() * 4.0;
                    for (block, &color) in row.iter().enumerate() {
                        let x = left + block.nearest_as::<f32>() * 4.0;
                        paint.fill([x, y, 4.0, 4.0], color);
                    }
                }
            }
            Custom::SectionGrid(grid) => {
                let diameter = grid.diameter().wrapping_as::<usize>();
                for (i, cell) in grid.cells.iter().enumerate().take(diameter * diameter) {
                    let x0 = left + (i % diameter).nearest_as::<f32>() * CELL_STEP;
                    let y0 = top + (i / diameter).nearest_as::<f32>() * CELL_STEP;
                    if cell.visible {
                        paint.fill([x0 - 1.0, y0 - 1.0, CELL + 2.0, CELL + 2.0], WHITE);
                    }
                    paint.fill([x0, y0, CELL, CELL], cell.color);
                }
            }
        }
    }
}

/// `DebugGroupContents`.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupContents {
    pub group: DebugGroup,
    pub lines: Vec<String>,
    pub facts: Vec<NamedFact>,
    pub custom: Vec<Custom>,
}

impl GroupContents {
    #[must_use]
    pub fn new(group: DebugGroup) -> Self {
        Self {
            group,
            lines: Vec::new(),
            facts: Vec::new(),
            custom: Vec::new(),
        }
    }

    fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.facts.is_empty() && self.custom.is_empty()
    }

    /// `extract`'s `fullHeight`, known without the font.
    fn height(&self) -> f32 {
        let rows = self.lines.len() + self.facts.len();
        let title = if self.group.title.is_empty() {
            0.0
        } else {
            LINE_HEIGHT
        };
        rows.nearest_as::<f32>() * LINE_HEIGHT
            + title
            + self.custom.iter().map(Custom::height).sum::<f32>()
    }

    /// `extract`: the title bar, the body, the facts with their names
    /// right-aligned, the lines, the custom renderers and the accent at
    /// the screen's edge.
    fn draw(&self, paint: &mut Paint<'_>, top: f32, side: Side, screen_width: f32) {
        let font = paint.font;
        let title_width = font.text_width(self.group.title);
        let mut full_width = self
            .lines
            .iter()
            .map(|line| font.text_width(line))
            .fold(0.0, f32::max);
        full_width = full_width.max(title_width + TITLE_PADDING);
        let name_width = self
            .facts
            .iter()
            .map(|(name, _)| font.text_width(name))
            .fold(0.0, f32::max);
        for (_, fact) in &self.facts {
            full_width = full_width.max(name_width + FACT_PADDING + fact.width(font));
        }
        for custom in &self.custom {
            full_width = full_width.max(custom.width());
        }
        let full_height = self.height();

        let left = match side {
            Side::Left => MARGIN,
            Side::Right => (screen_width - MARGIN - full_width).round(),
        };
        let mut y = top;
        if !self.group.title.is_empty() {
            paint.fill(
                [left - 1.0, y - 1.0, full_width + 2.0, LINE_HEIGHT],
                TITLE_BACKGROUND,
            );
            paint.text(self.group.title, left + TITLE_PADDING, y, WHITE);
            y += LINE_HEIGHT;
        }
        paint.fill(
            [
                left - 1.0,
                y - 1.0,
                full_width + 2.0,
                top + full_height + 2.0 - y,
            ],
            BACKGROUND,
        );
        for (name, fact) in &self.facts {
            let x = left + (name_width - font.text_width(name)).round();
            let end = x + paint.text(name, x, y, TEXT);
            paint.text(":", end, y, TEXT);
            let mut x = left + name_width + FACT_PADDING;
            for (tone, span) in fact.spans() {
                let color = match *tone {
                    Tone::Text => FACT_TEXT,
                    Tone::Value => WHITE,
                    Tone::Argb(color) => color,
                };
                x += paint.text(span, x, y, color);
            }
            y += LINE_HEIGHT;
        }
        if !self.facts.is_empty() && !self.lines.is_empty() {
            y += 2.0;
        }
        for line in &self.lines {
            if !line.is_empty() {
                paint.text(line, left, y, TEXT);
            }
            y += LINE_HEIGHT;
        }
        for custom in &self.custom {
            custom.draw(paint, left, y);
            y += custom.height();
        }
        if let Some(rgb) = self.group.accent {
            let x = match side {
                Side::Left => 0.0,
                Side::Right => screen_width - 1.0,
            };
            paint.fill([x, top - 1.0, 1.0, full_height + 2.0], 0xFF00_0000 | rgb);
        }
    }
}

/// `DebugScreenDisplayer`: where the entries put what they show. Priority
/// lines alternate between the columns; the groups keep the order they
/// were first added in (vanilla's `LinkedHashMap`).
#[derive(Default)]
pub struct Displayer {
    left_priority: Vec<String>,
    right_priority: Vec<String>,
    groups: Vec<GroupContents>,
}

impl Displayer {
    /// `addPriorityLine`.
    pub fn priority(&mut self, line: String) {
        if self.left_priority.len() > self.right_priority.len() {
            self.right_priority.push(line);
        } else {
            self.left_priority.push(line);
        }
    }

    fn contents(&mut self, group: DebugGroup) -> &mut GroupContents {
        let at = if let Some(at) = self.groups.iter().position(|g| g.group.id == group.id) {
            at
        } else {
            self.groups.push(GroupContents::new(group));
            self.groups.len() - 1
        };
        &mut self.groups[at]
    }

    /// `addToGroup(group, String)`.
    pub fn line(&mut self, group: DebugGroup, line: impl Into<String>) {
        self.contents(group).lines.push(line.into());
    }

    /// `addToGroup(group, Collection<String>)`.
    pub fn lines(&mut self, group: DebugGroup, lines: impl IntoIterator<Item = String>) {
        self.contents(group).lines.extend(lines);
    }

    /// `addFactToGroup`.
    pub fn fact(&mut self, group: DebugGroup, name: impl Into<String>, fact: Fact) {
        self.contents(group).facts.push((name.into(), fact));
    }

    pub fn facts(&mut self, group: DebugGroup, facts: impl IntoIterator<Item = NamedFact>) {
        self.contents(group).facts.extend(facts);
    }

    /// `addToGroup(group, DebugCustomRenderer)`.
    pub fn custom(&mut self, group: DebugGroup, custom: Custom) {
        self.contents(group).custom.push(custom);
    }

    /// The miscellaneous group goes last, whenever it was first added.
    pub fn misc_last(&mut self) {
        if let Some(at) = self.groups.iter().position(|g| g.group == groups::MISC) {
            let misc = self.groups.remove(at);
            self.groups.push(misc);
        }
    }

    #[cfg(test)]
    pub(crate) fn group_ids(&self) -> Vec<&'static str> {
        self.groups.iter().map(|g| g.group.id).collect()
    }
}

/// `DebugColumn`: the groups it drew last frame and this one.
#[derive(Default)]
struct Column {
    previous: Vec<&'static str>,
    current: Vec<&'static str>,
    height: f32,
}

impl Column {
    fn new_frame(&mut self) {
        self.previous = std::mem::take(&mut self.current);
        self.height = MARGIN_TOP;
    }

    fn is_full(&self, max_height: f32) -> bool {
        self.height >= max_height
    }

    fn add(&mut self, contents: GroupContents, side: Side, placed: &mut Vec<Placed>) {
        let height = contents.height();
        self.current.push(contents.group.id);
        placed.push(Placed {
            contents,
            side,
            top: self.height,
        });
        self.height += height + LINE_HEIGHT;
    }
}

/// A group where it is drawn this frame.
pub struct Placed {
    pub contents: GroupContents,
    pub side: Side,
    pub top: f32,
}

/// Both columns, kept across frames so a group stays on its side.
#[derive(Default)]
pub struct Columns {
    left: Column,
    right: Column,
}

impl Columns {
    /// `clearColumnCache`.
    pub fn clear(&mut self) {
        self.left = Column::default();
        self.right = Column::default();
    }

    /// `extractRenderState`'s placement on a screen `height` high: the
    /// priority lines first, then each group in the column it was in last
    /// frame, then those with a column they would rather be in, then the
    /// rest into the shorter column. What fits in neither is left out.
    pub fn layout(&mut self, displayer: Displayer, height: f32) -> Vec<Placed> {
        let Displayer {
            left_priority,
            right_priority,
            mut groups,
        } = displayer;
        let mut placed = Vec::new();
        self.left.new_frame();
        self.right.new_frame();
        for (lines, column, side) in [
            (left_priority, &mut self.left, Side::Left),
            (right_priority, &mut self.right, Side::Right),
        ] {
            if !lines.is_empty() {
                let mut priority = GroupContents::new(groups::PRIORITY);
                priority.lines = lines;
                column.add(priority, side, &mut placed);
            }
        }
        groups.retain(|g| !g.is_empty());

        for (column, side) in [(&mut self.left, Side::Left), (&mut self.right, Side::Right)] {
            for id in column.previous.clone() {
                if column.is_full(height) {
                    continue;
                }
                if let Some(at) = groups.iter().position(|g| g.group.id == id) {
                    column.add(groups.remove(at), side, &mut placed);
                }
            }
        }

        let mut rest = Vec::with_capacity(groups.len());
        for contents in groups {
            let (column, side) = match contents.group.column {
                Some(Side::Left) => (&mut self.left, Side::Left),
                Some(Side::Right) => (&mut self.right, Side::Right),
                None => {
                    rest.push(contents);
                    continue;
                }
            };
            if column.is_full(height) {
                rest.push(contents);
            } else {
                column.add(contents, side, &mut placed);
            }
        }

        for contents in rest {
            if self.left.height < self.right.height && !self.left.is_full(height) {
                self.left.add(contents, Side::Left, &mut placed);
            } else if !self.right.is_full(height) {
                self.right.add(contents, Side::Right, &mut placed);
            }
        }
        placed
    }
}

/// What groups draw with.
pub struct Paint<'a> {
    pub draw_list: &'a mut DrawList,
    pub font: &'a Font,
    pub font_textures: &'a [TextureId],
    pub white: TextureId,
}

impl Paint<'_> {
    fn fill(&mut self, rect: [f32; 4], color: u32) {
        self.draw_list
            .push_rect(self.white, rect, [0.0, 0.0, 1.0, 1.0], argb(color));
    }

    /// Its width.
    fn text(&mut self, text: &str, x: f32, y: f32, color: u32) -> f32 {
        self.font
            .push_text_flat(self.draw_list, self.font_textures, text, x, y, argb(color))
    }

    /// Each placed group, on a screen `screen_width` wide.
    pub fn draw(&mut self, placed: &[Placed], screen_width: f32) {
        for group in placed {
            group
                .contents
                .draw(self, group.top, group.side, screen_width);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(group: DebugGroup, n: usize) -> (DebugGroup, Vec<String>) {
        (group, (0..n).map(|i| format!("line {i}")).collect())
    }

    fn layout(
        columns: &mut Columns,
        groups: &[(DebugGroup, Vec<String>)],
    ) -> Vec<(&'static str, Side, f32)> {
        let mut displayer = Displayer::default();
        displayer.priority("version".into());
        displayer.priority("fps".into());
        for (group, lines) in groups {
            displayer.lines(*group, lines.clone());
        }
        columns
            .layout(displayer, 1000.0)
            .into_iter()
            .map(|p| (p.contents.group.id, p.side, p.top))
            .collect()
    }

    #[test]
    fn priority_lines_alternate_and_groups_keep_their_order() {
        let mut displayer = Displayer::default();
        for line in ["a", "b", "c"] {
            displayer.priority(line.into());
        }
        assert_eq!(displayer.left_priority, ["a", "c"]);
        assert_eq!(displayer.right_priority, ["b"]);
        displayer.fact(groups::MISC, "Day", Fact::of(3));
        displayer.line(groups::POSITION, "XYZ");
        displayer.line(groups::LIGHT, "Light");
        displayer.line(groups::POSITION, "Speed");
        displayer.misc_last();
        assert_eq!(displayer.group_ids(), ["position", "light", "misc"]);
        assert_eq!(displayer.groups[0].lines, ["XYZ", "Speed"]);
    }

    #[test]
    fn groups_go_to_their_column_then_the_shorter_one() {
        let mut columns = Columns::default();
        let placed = layout(
            &mut columns,
            &[
                lines(groups::LIGHT, 1),
                lines(groups::MEMORY, 3),
                lines(groups::POSITION, 5),
                lines(groups::HEIGHTMAP, 1),
            ],
        );
        // Priority lines 9 high from 2; a gap of 9 after each group.
        assert_eq!(
            placed,
            [
                ("priority", Side::Left, 2.0),
                ("priority", Side::Right, 2.0),
                ("memory", Side::Right, 20.0),
                ("position", Side::Left, 20.0),
                // Left 20 + 54 + 9 = 83, right 20 + 36 + 9 = 65: right.
                ("light", Side::Right, 65.0),
                // Right 65 + 18 + 9 = 92: left.
                ("heightmap", Side::Left, 83.0),
            ]
        );
    }

    #[test]
    fn a_group_stays_in_the_column_it_was_in() {
        let mut columns = Columns::default();
        layout(
            &mut columns,
            &[lines(groups::LIGHT, 1), lines(groups::MEMORY, 3)],
        );
        // The light went left, as the shorter; now the left is taller, but
        // it stays.
        let placed = layout(
            &mut columns,
            &[
                lines(groups::LIGHT, 20),
                lines(groups::MEMORY, 3),
                lines(groups::HEIGHTMAP, 1),
            ],
        );
        let side = |id| placed.iter().find(|p| p.0 == id).map(|p| p.1);
        assert_eq!(side("light"), Some(Side::Left));
        assert_eq!(side("heightmap"), Some(Side::Right));
        columns.clear();
        assert!(columns.left.previous.is_empty() && columns.left.current.is_empty());
    }

    #[test]
    fn what_fits_in_neither_column_is_left_out() {
        let mut columns = Columns::default();
        let mut displayer = Displayer::default();
        displayer.lines(groups::MEMORY, (0..20).map(|i| i.to_string()));
        displayer.lines(groups::SYSTEM_SPECS, (0..20).map(|i| i.to_string()));
        displayer.lines(groups::LIGHT, ["x".to_owned()]);
        let placed = columns.layout(displayer, 100.0);
        let ids: Vec<_> = placed
            .iter()
            .map(|p| (p.contents.group.id, p.side))
            .collect();
        // Memory fills the right; system specs would rather go right too,
        // so it goes with the rest: to the shorter left, then light has
        // no room.
        assert_eq!(ids, [("memory", Side::Right), ("system_specs", Side::Left)]);
    }

    #[test]
    fn heights_count_the_title_facts_and_renderers() {
        let mut light = GroupContents::new(groups::LIGHT);
        light.facts.push(("Light".into(), Fact::of(15)));
        light.custom.push(Custom::Lightmap(Box::new([0; 256])));
        assert!((light.height() - (9.0 + 9.0 + 64.0)).abs() < f32::EPSILON);
        let mut rendering = GroupContents::new(groups::CHUNK_RENDERING);
        rendering.custom.push(Custom::SectionGrid(SectionGrid {
            radius: 2,
            cells: vec![GridCell::default(); 25],
        }));
        assert!((rendering.height() - (9.0 + 23.0)).abs() < f32::EPSILON);
        let fact = Fact::new().value("Integrated").text(" @ ").value("3.2");
        assert_eq!(fact.plain(), "Integrated @ 3.2");
        assert_eq!(fact.spans()[1].0, Tone::Text);
    }
}
