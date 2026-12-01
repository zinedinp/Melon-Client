//! The HDR calibration screen: the output pass shows a test pattern in
//! place of the scene (`hdr/pattern.glsl`) while the peak or the paper
//! white slider moves, as games' HDR calibration does.

use crate::screen::{ConfigChange, CursorKind, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::options::value_label;
use crate::text::font::LINE_HEIGHT;
use crate::widgets::Ui;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, BUTTON_W, HeaderFooter};
use crate::widgets::options_list::OptionEntry as _;
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::slider::Slider;
use melon_render::hdr::output::{HdrPattern, Output};
use melon_settings::options::Config;

use super::hdr::HdrOption;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CalibrationButton {
    /// Peak's pattern or the paper white's.
    Pattern,
    Done,
}

const GREY: [f32; 4] = [0.63, 0.63, 0.63, 1.0];

/// Test patterns for the peak and the paper white, the slider of the one shown.
pub(crate) struct HdrCalibrationScreen {
    pattern: HdrPattern,
    slider: Slider,
    widgets: WidgetSet<CalibrationButton>,
    layout: HeaderFooter,
    /// Slider moves not yet handed out ([`Screen::poll`]).
    pending: Vec<ConfigChange>,
}

impl HdrCalibrationScreen {
    #[must_use]
    pub(crate) fn new(config: &Config) -> Self {
        let mut screen = Self {
            pattern: HdrPattern::Peak,
            slider: Slider::new(1, 0, BUTTON_W * 2.0 + 8.0, BUTTON_H),
            widgets: WidgetSet::new()
                .with_button(
                    CalibrationButton::Pattern,
                    Button::sized("melon.options.hdr.calibrate.pattern", BUTTON_W, BUTTON_H),
                )
                .with_button(
                    CalibrationButton::Done,
                    Button::sized("gui.done", BUTTON_W, BUTTON_H),
                ),
            layout: HeaderFooter::DEFAULT,
            pending: Vec::new(),
        };
        screen.sync_slider(config);
        screen
    }

    /// The setting the slider moves.
    fn option(&self) -> HdrOption {
        match self.pattern {
            HdrPattern::Peak => HdrOption::Peak,
            HdrPattern::PaperWhite => HdrOption::PaperWhite,
        }
    }

    fn sync_slider(&mut self, config: &Config) {
        let (steps, step) = self.option().slider(config).unwrap_or((1, 0));
        let (x, y) = (self.slider.x, self.slider.y);
        self.slider = Slider::new(steps, step, self.slider.w, self.slider.h);
        (self.slider.x, self.slider.y) = (x, y);
    }

    fn act(&mut self, button: CalibrationButton, ctx: &ScreenContext) -> ScreenAction {
        ctx.click();
        match button {
            CalibrationButton::Pattern => {
                self.pattern = match self.pattern {
                    HdrPattern::Peak => HdrPattern::PaperWhite,
                    HdrPattern::PaperWhite => HdrPattern::Peak,
                };
                self.sync_slider(ctx.config);
                ScreenAction::None
            }
            CalibrationButton::Done => ScreenAction::Back,
        }
    }
}

impl Screen for HdrCalibrationScreen {
    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let y = self.layout.footer_button_y(height);
        self.widgets.centered_row(
            &[CalibrationButton::Pattern, CalibrationButton::Done],
            width,
            y,
            8.0,
        );
        self.slider.x = ((width - self.slider.w) / 2.0).floor();
        self.slider.y = y - BUTTON_H - 6.0;
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.widgets.hover(x, y);
        self.slider.update_hover(x, y);
        if self.slider.drag(x) {
            self.pending
                .push(self.option().set_step(self.slider.step()));
        }
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        if self.slider.press(x, y) == Some(true) {
            self.pending
                .push(self.option().set_step(self.slider.step()));
        }
        self.widgets
            .click(x, y)
            .map_or(ScreenAction::None, |b| self.act(b, ctx))
    }

    fn on_mouse_up(&mut self, _x: f32, _y: f32, ctx: &ScreenContext) {
        if self.slider.release() {
            ctx.click();
        }
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(b) => self.act(b, ctx),
            _ => ScreenAction::None,
        }
    }

    fn poll(&mut self) -> ScreenAction {
        ScreenAction::change_config(std::mem::take(&mut self.pending))
    }

    fn refresh_config(&mut self, config: &Config) {
        let step = self.option().slider(config).map_or(0, |(_, s)| s);
        self.slider.set_step(step);
    }

    /// The pattern is the background: no blur, no menu backdrop.
    fn blurs_background(&self) -> bool {
        false
    }

    fn hdr_pattern(&self) -> Option<HdrPattern> {
        Some(self.pattern)
    }

    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        let lang = ctx.lang;
        ui.title(
            lang.get("melon.options.hdr.calibrate.title"),
            self.layout.title_y(),
        );
        let hdr = ctx
            .hdr
            .output
            .is_some_and(|active| !matches!(active.output, Output::Sdr(_)));
        let hint = if hdr {
            match self.pattern {
                HdrPattern::Peak => "melon.options.hdr.calibrate.peak.hint",
                HdrPattern::PaperWhite => "melon.options.hdr.calibrate.paperWhite.hint",
            }
        } else {
            "melon.options.hdr.calibrate.sdr"
        };
        ui.title_colored(
            lang.get(hint),
            self.layout.title_y() + LINE_HEIGHT + 4.0,
            GREY,
        );
        self.slider.draw_labeled(ui, &self.option().label_in(ctx));
        let pattern = value_label(
            lang,
            "melon.options.hdr.calibrate.pattern",
            lang.get(match self.pattern {
                HdrPattern::Peak => "melon.options.hdr.peak",
                HdrPattern::PaperWhite => "melon.options.hdr.paperWhite",
            }),
        );
        self.widgets.draw_with(ui, |id| {
            (id == CalibrationButton::Pattern).then(|| pattern.clone())
        });
    }
}
