//! The toasts over everything, in the menus and in a world (`Gui.update` and
//! the toasts' layer of `Gui.extractRenderState`).

use std::time::Instant;

use super::{Env, RunningState};
use melon_audio::SoundInstance;
use melon_base::gfx::quad::DrawList;
use melon_gui::hud::item_slot::ItemPainter;
use melon_gui::toast::{self, ToastContext, ToastDraw};

/// `ToastManager.update` then its drawing over a `width` wide GUI, unless
/// `hidden` (F1). `items` draws the recipe toasts' items, in a world.
pub(super) fn update_and_draw(
    draw_list: &mut DrawList,
    env: &Env,
    items: Option<ItemPainter>,
    width: f32,
    hidden: bool,
) {
    let mut toasts = toast::manager();
    toasts.set_setting(env.config.toasts);
    let ctx = ToastContext {
        font: &env.gui_assets.font,
        display_time: env.config.notification_display_time,
    };
    toasts.update(Instant::now(), &ctx, &mut |sound| {
        env.audio.play(&SoundInstance::of(sound));
    });
    if hidden {
        return;
    }
    let mut out = ToastDraw {
        list: draw_list,
        gui: &env.gui_assets,
        lang: &env.lang,
        items,
    };
    toasts.draw(&mut out, width);
}

impl RunningState {
    /// `Tutorial.setStep`'s `Options.save`.
    pub(super) fn save_tutorial_step(&mut self) {
        let Some(step) = self
            .world
            .as_mut()
            .and_then(crate::game::InWorld::take_tutorial_step)
        else {
            return;
        };
        let mut config = self.env.config.clone();
        config.tutorial_step = step;
        self.set_config(config);
    }
}
