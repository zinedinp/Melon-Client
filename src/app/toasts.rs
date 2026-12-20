//! The toasts over everything, in the menus and in a world (`Gui.update` and
//! the toasts' layer of `Gui.extractRenderState`).

use std::time::Instant;

use super::{Env, RunningState};
use melon_audio::SoundInstance;
use melon_audio::source::SoundSource;
use melon_base::gfx::quad::DrawList;
use melon_gui::hud::item_slot::ItemPainter;
use melon_gui::toast::{self, ToastContext, ToastDraw};
use melon_settings::options::Config;

/// `ToastManager.update` then its drawing over a `width` wide GUI, unless
/// `hidden` (F1). The `pause_menu` shows the song that plays either way. `items` draws the recipe toasts' items, in a world.
pub(super) fn update_and_draw(
    draw_list: &mut DrawList,
    env: &Env,
    items: Option<ItemPainter>,
    width: f32,
    (hidden, pause_menu): (bool, bool),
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
    let mut out = ToastDraw {
        list: draw_list,
        gui: &env.gui_assets,
        lang: &env.lang,
        items,
    };
    if pause_menu && music_audible(&env.config) {
        toasts.draw_pause_song(&mut out);
    }
    if !hidden {
        toasts.draw(&mut out, width, pause_menu);
    }
}

/// `getFinalSoundSourceVolume(MUSIC) > 0`.
pub(super) fn music_audible(config: &Config) -> bool {
    config.sound_volumes.final_volume(SoundSource::Music) > 0.0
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

    /// `Minecraft.tick`: the first multiplayer world shows the Other Players hint
    /// (`Gui.addSocialInteractionsToast`), once; `joinedFirstServer` saved. A
    /// multiplayer world never pauses, so there is no `pause` check.
    pub(super) fn first_server_join(&mut self) {
        let multiplayer = self
            .world
            .as_ref()
            .is_some_and(crate::game::InWorld::is_multiplayer_server);
        if self.env.config.joined_first_server || !multiplayer {
            return;
        }
        let config = &self.env.config;
        let hint = melon_gui::tutorial::other_players_toast(
            &self.env.lang,
            &config.input.binds,
            config.notification_display_time,
        );
        toast::manager().add(hint);
        let mut config = config.clone();
        config.joined_first_server = true;
        self.set_config(config);
    }
}
