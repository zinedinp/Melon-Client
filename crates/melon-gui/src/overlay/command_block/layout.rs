//! Where the parts of a command block's edit screen are.

use super::CommandHolder;
use crate::widgets::Rect;

/// `commandEdit`'s and `previousEdit`'s left edge from the middle.
const LEFT: f32 = 150.0;
const HEIGHT: f32 = 20.0;
/// Where `CommandBlockEditScreen.addExtraControls` puts its buttons.
const OPTIONS_Y: f32 = 165.0;

/// The screen's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    /// `outputButton`: O or X, whether the last output is kept.
    Track,
    /// `modeButton`.
    Mode,
    /// `conditionalButton`.
    Conditional,
    /// `autoexecButton`.
    Trigger,
    Done,
    Cancel,
}

impl Part {
    /// In the order they are added, which Tab follows.
    const BLOCK: [Self; 6] = [
        Self::Track,
        Self::Mode,
        Self::Conditional,
        Self::Trigger,
        Self::Done,
        Self::Cancel,
    ];
    /// A minecart has no options.
    const MINECART: [Self; 3] = [Self::Track, Self::Done, Self::Cancel];
}

/// The layout for a GUI size.
#[derive(Clone, Copy)]
pub(super) struct Layout {
    /// `width / 2`.
    middle: f32,
    height: f32,
    /// `getPreviousY`.
    previous_y: f32,
    parts: &'static [Part],
}

impl Layout {
    pub(super) fn new((width, height): (f32, f32), holder: CommandHolder) -> Self {
        let (previous_y, parts): (_, &'static [Part]) = match holder {
            CommandHolder::Block { .. } => (135.0, &Part::BLOCK),
            CommandHolder::Minecart { .. } => (150.0, &Part::MINECART),
        };
        Self {
            middle: (width / 2.0).floor(),
            height,
            previous_y,
            parts,
        }
    }

    /// `commandEdit`.
    pub(super) const fn command(&self) -> Rect {
        Rect::new(self.middle - LEFT, 50.0, 300.0, HEIGHT)
    }

    /// `previousEdit`.
    pub(super) const fn previous(&self) -> Rect {
        Rect::new(self.middle - LEFT, self.previous_y, 276.0, HEIGHT)
    }

    /// Where the last output's text is: x, y and width.
    pub(super) const fn previous_text(&self) -> (f32, f32, f32) {
        let field = self.previous();
        (field.x + 4.0, field.y + 6.0, field.w - 8.0)
    }

    /// The labels' left edge.
    pub(super) const fn label_x(&self) -> f32 {
        self.middle - LEFT + 1.0
    }

    /// `PREVIOUS_OUTPUT_LABEL`'s y.
    pub(super) const fn previous_label_y(&self) -> f32 {
        self.previous_y - 10.0
    }

    /// The buttons this screen has, each with its place.
    pub(super) fn buttons(self) -> impl Iterator<Item = (Part, Rect)> {
        self.parts
            .iter()
            .map(move |&part| (part, self.button(part)))
    }

    fn button(&self, part: Part) -> Rect {
        let bottom = (self.height / 4.0).floor() + 132.0;
        let (x, y, w) = match part {
            Part::Track => (130.0, self.previous_y, 20.0),
            Part::Mode => (-154.0, OPTIONS_Y, 100.0),
            Part::Conditional => (-50.0, OPTIONS_Y, 100.0),
            Part::Trigger => (54.0, OPTIONS_Y, 100.0),
            Part::Done => (-154.0, bottom, 150.0),
            Part::Cancel => (4.0, bottom, 150.0),
        };
        Rect::new(self.middle + x, y, w, HEIGHT)
    }
}
