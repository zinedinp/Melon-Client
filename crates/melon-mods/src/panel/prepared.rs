//! A panel's content made ready to draw once when a module sets it:
//! stacks decoded, texts parsed. Frames only read it.

use melon_gui::text::StyledText;
use melon_world::item_model::KeyedStack;
use pumpkin_data::item_stack::ItemStack;

use crate::bindings::panel::{self, Content, KeyBinding, Region};
use crate::bindings::types::{Align, Direction, Rect};
use crate::host::items::stack::from_wit;

/// `[x, y, w, h]`.
pub(crate) type Bounds = [f32; 4];

pub(crate) const fn bounds(rect: &Rect) -> Bounds {
    [rect.x, rect.y, rect.width, rect.height]
}

pub(crate) fn contains([x, y, w, h]: Bounds, (mx, my): (f32, f32)) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}

/// What an item op shows on hover.
pub(crate) struct ItemTooltip {
    pub shown: bool,
    pub extra: Vec<StyledText>,
}

pub(crate) enum Op {
    Item {
        stack: KeyedStack,
        at: (f32, f32),
        decorations: bool,
        tooltip: ItemTooltip,
    },
    Cycle {
        stacks: Vec<KeyedStack>,
        at: (f32, f32),
        period: u32,
        tooltip: ItemTooltip,
    },
    Sprite {
        id: String,
        rect: Bounds,
    },
    /// `uv` already divided by the texture's size.
    Texture {
        id: String,
        rect: Bounds,
        uv: [f32; 4],
    },
    Text {
        text: StyledText,
        at: (f32, f32),
        color: u32,
        shadow: bool,
        align: Align,
        max_width: Option<f32>,
    },
    Fill {
        rect: Bounds,
        color: u32,
    },
    Progress {
        id: String,
        rect: Bounds,
        direction: Direction,
        ticks: u32,
    },
    Tooltip {
        rect: Bounds,
        lines: Vec<StyledText>,
    },
    Entity {
        entity: String,
        rect: Bounds,
    },
    Field {
        field: u32,
        rect: Bounds,
    },
}

pub(crate) struct Prepared {
    pub ops: Vec<Op>,
    pub regions: Vec<Region>,
    pub keys: Vec<KeyBinding>,
    pub modal: bool,
}

fn keyed(stack: &crate::bindings::stack::ItemStack) -> KeyedStack {
    KeyedStack::new(from_wit(stack).unwrap_or_else(|| ItemStack::EMPTY.clone()))
}

fn texts(lines: &[String]) -> Vec<StyledText> {
    lines.iter().map(|l| StyledText::formatted(l)).collect()
}

fn op(op: &panel::Op) -> Op {
    match op {
        panel::Op::Item(i) => Op::Item {
            stack: keyed(&i.stack),
            at: (i.x, i.y),
            decorations: i.decorations,
            tooltip: ItemTooltip {
                shown: i.tooltip,
                extra: texts(&i.extra),
            },
        },
        panel::Op::Cycle(c) => Op::Cycle {
            stacks: c.stacks.iter().map(keyed).collect(),
            at: (c.x, c.y),
            period: c.period.max(1),
            tooltip: ItemTooltip {
                shown: c.tooltip,
                extra: texts(&c.extra),
            },
        },
        panel::Op::Sprite(s) => Op::Sprite {
            id: s.sprite.clone(),
            rect: bounds(&s.rect),
        },
        panel::Op::Texture(t) => {
            let (tw, th) = (t.texture_width.max(1.0), t.texture_height.max(1.0));
            Op::Texture {
                id: t.texture.clone(),
                rect: bounds(&t.rect),
                uv: [
                    t.uv.x / tw,
                    t.uv.y / th,
                    (t.uv.x + t.uv.width) / tw,
                    (t.uv.y + t.uv.height) / th,
                ],
            }
        }
        panel::Op::Text(t) => Op::Text {
            text: StyledText::formatted(&t.text),
            at: (t.x, t.y),
            color: t.color,
            shadow: t.shadow,
            align: t.align,
            max_width: t.max_width,
        },
        panel::Op::Fill(f) => Op::Fill {
            rect: bounds(&f.rect),
            color: f.color,
        },
        panel::Op::Progress(p) => Op::Progress {
            id: p.sprite.clone(),
            rect: bounds(&p.rect),
            direction: p.direction,
            ticks: p.ticks.max(1),
        },
        panel::Op::Tooltip(t) => Op::Tooltip {
            rect: bounds(&t.rect),
            lines: texts(&t.lines),
        },
        panel::Op::Entity(e) => Op::Entity {
            entity: e.entity.clone(),
            rect: bounds(&e.rect),
        },
        panel::Op::Field(f) => Op::Field {
            field: f.field,
            rect: bounds(&f.rect),
        },
    }
}

impl Prepared {
    pub(crate) fn new(content: &Content) -> Self {
        Self {
            ops: content.ops.iter().map(op).collect(),
            regions: content.regions.clone(),
            keys: content.keys.clone(),
            modal: content.modal,
        }
    }

    /// The sprite and texture ids it draws.
    pub(crate) fn texture_ids(&self) -> impl Iterator<Item = &str> {
        self.ops.iter().filter_map(|op| match op {
            Op::Sprite { id, .. } | Op::Texture { id, .. } | Op::Progress { id, .. } => {
                Some(id.as_str())
            }
            _ => None,
        })
    }

    /// The stack of the item or cycle op under `mouse`, shown at `cycle`.
    pub(crate) fn stack_at(&self, mouse: (f32, f32), cycle: u32) -> Option<&KeyedStack> {
        self.ops.iter().rev().find_map(|op| match op {
            Op::Item { stack, at, .. } if contains([at.0, at.1, 16.0, 16.0], mouse) => Some(stack),
            Op::Cycle {
                stacks, at, period, ..
            } if contains([at.0, at.1, 16.0, 16.0], mouse) => cycled(stacks, *period, cycle),
            _ => None,
        })
    }
}

/// The stack a cycle shows at tick `time`.
pub(crate) fn cycled(stacks: &[KeyedStack], period: u32, time: u32) -> Option<&KeyedStack> {
    let len = u32::try_from(stacks.len()).ok().filter(|&n| n > 0)?;
    stacks.get(usize::try_from(time / period % len).ok()?)
}
