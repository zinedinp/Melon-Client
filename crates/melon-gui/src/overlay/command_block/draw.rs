//! `AbstractCommandBlockEditScreen.extractRenderState`.

use super::layout::Part;
use super::{CommandBlockOverlay, CommandHolder, Field, Mode};
use crate::background::push_transparent_background;
use crate::overlay::OverlayDraw;
use crate::overlay::widgets::ButtonState;
use crate::text::{self, StyledText, colors};
use melon_assets::i18n::Lang;
use melon_core::math::argb;

/// The labels' `-6250336`.
const LABEL_COLOR: [f32; 3] = [160.0 / 255.0; 3];
/// `EditBox.DEFAULT_TEXT_COLOR_UNEDITABLE`.
const READ_ONLY_COLOR: [f32; 4] = argb(0xFF70_7070);

impl CommandBlockOverlay {
    /// The value a button shows (`CycleButton.displayOnlyValue`), or its label.
    fn label<'a>(&self, part: Part, lang: &'a Lang) -> &'a str {
        let options = match self.holder {
            CommandHolder::Block { options, .. } => Some(options),
            CommandHolder::Minecart { .. } => None,
        };
        let key = match (part, options) {
            (Part::Track, _) => return if self.track_output { "O" } else { "X" },
            (Part::Done, _) => "gui.done",
            (Part::Cancel, _) => "gui.cancel",
            // A minecart's screen has none of the rest.
            (Part::Mode | Part::Conditional | Part::Trigger, None) => return "",
            (Part::Mode, Some(options)) => match options.mode {
                Mode::Sequence => "advMode.mode.sequence",
                Mode::Auto => "advMode.mode.auto",
                Mode::Redstone => "advMode.mode.redstone",
            },
            (Part::Conditional, Some(options)) if options.conditional => "advMode.mode.conditional",
            (Part::Conditional, Some(_)) => "advMode.mode.unconditional",
            (Part::Trigger, Some(options)) if options.automatic => "advMode.mode.autoexec.bat",
            (Part::Trigger, Some(_)) => "advMode.mode.redstoneTriggered",
        };
        lang.get(key)
    }

    pub(super) fn draw_screen(&mut self, ui: &mut OverlayDraw) {
        self.size = ui.size;
        let (width, height) = ui.size;
        let (painter, widgets, lang) = (ui.painter, ui.textures.widgets, ui.lang);
        let layout = self.layout();
        let list = &mut *ui.draw_list;
        push_transparent_background(list, painter.white, width, height);

        let title = StyledText::plain(lang.get("advMode.setCommand"));
        let title_x = (width / 2.0).floor() - (text::width(painter.font, &title) / 2.0).floor();
        text::draw(list, &painter.paint(colors::WHITE), &title, title_x, 20.0);
        let paint = painter.paint(LABEL_COLOR);
        let label = StyledText::plain(lang.get("advMode.command"));
        text::draw(list, &paint, &label, layout.label_x(), 40.0);

        let command = layout.command();
        let typing = self.focus == Field::Command;
        widgets.draw_field(list, command, typing);
        self.line.draw_text(list, painter, command, None, typing);

        if !self.previous.is_empty() {
            let label = StyledText::plain(lang.get("advMode.previousOutput"));
            let y = layout.previous_label_y();
            text::draw(list, &paint, &label, layout.label_x(), y);
            widgets.draw_field(list, layout.previous(), !typing);
            let (x, y, w) = layout.previous_text();
            // Never `focused`: a field that can't be edited shows no cursor.
            self.previous
                .draw(list, painter.glyphs(), (x, y), w, READ_ONLY_COLOR, false);
        }

        let over_list = self.line.over_suggestions(painter.font, command);
        let hovered = self.button_at(self.line.mouse).filter(|_| !over_list);
        for (part, rect) in layout.buttons() {
            let state = if !self.is_active(part) {
                ButtonState::Disabled
            } else if hovered == Some(part) {
                ButtonState::Hovered
            } else {
                ButtonState::Normal
            };
            widgets.draw_button(list, painter, rect, self.label(part, lang), state);
        }

        self.line.draw_usage(list, painter, command);
        self.line.draw_suggestions(list, painter, command, ui.size);
    }
}
