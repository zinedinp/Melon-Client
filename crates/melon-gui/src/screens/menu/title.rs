//! Vanilla `TitleScreen.init()` / `extractRenderState`.

use crate::screen::{CursorKind, FriendsRole, Screen, ScreenAction, ScreenContext, TextEvent};
use crate::screens::friends::{self, FriendsButton};
use crate::screens::menu::create_world::CreateWorldScreen;
use crate::screens::menu::multiplayer::MultiplayerScreen;
use crate::screens::menu::singleplayer::SingleplayerScreen;
use crate::screens::mods::{self, ModsScreen};
use crate::screens::options::OptionsScreen;
use crate::screens::options::accessibility::accessibility_options_screen;
use crate::screens::options::language::LanguageScreen;
use crate::screens::realms::main_screen::RealmsMainScreen;
use crate::screens::realms::notifications::{
    RealmsNotificationsScreen, multiplayer_disabled_reason,
};
use crate::screens::reporting::draft::{draft_report_handled, draw_draft_icon};
use crate::screens::social::feed::Feed;
use crate::text::splash;
use crate::widgets::button::Button;
use crate::widgets::layout::{BUTTON_H, WIDE_BUTTON_W, quarter};
use crate::widgets::set::{KeyResult, WidgetSet};
use crate::widgets::{Ui, Widget};
use melon_net::singleplayer;
use melon_settings::options::Toggle;
use std::time::Instant;

const HALF_BUTTON_W: f32 = 98.0;
const SPACING: f32 = 24.0;
const ICON_SIZE: f32 = 20.0;
const ICON_GAP: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Id {
    Singleplayer,
    Multiplayer,
    Realms,
    /// Beside Realms while zip mods are on (Mod Menu's shrunk Realms button).
    Mods,
    Options,
    Quit,
    Friends,
    Language,
    Accessibility,
}

pub struct TitleScreen {
    widgets: WidgetSet<Id>,
    /// Where the mouse last was, for the icon buttons' tooltips.
    mouse: (f32, f32),
    splash_text: String,
    splash_start: Instant,
    /// `"Melon <version> <suffix>"`, built once per language.
    version: String,
    /// The friends button's badge.
    friends: FriendsButton,
    /// `mods/` holds a mod that is on.
    mods: bool,
    /// `realmsNotificationsScreen`: the icons on the Realms button.
    realms: RealmsNotificationsScreen,
    /// `getMultiplayerDisabledReason`: why the Realms button is off, if it is.
    realms_disabled: Option<&'static str>,
}

fn version_text(suffix: &str) -> String {
    format!("Melon {} {suffix}", env!("CARGO_PKG_VERSION"))
}

impl TitleScreen {
    #[must_use]
    pub fn new(splashes: &[String], ctx: &ScreenContext) -> Self {
        Self {
            widgets: WidgetSet::new()
                .with_button(
                    Id::Singleplayer,
                    Button::sized("menu.singleplayer", WIDE_BUTTON_W, BUTTON_H),
                )
                .with_button(
                    Id::Multiplayer,
                    Button::sized("menu.multiplayer", WIDE_BUTTON_W, BUTTON_H),
                )
                .with_button(
                    Id::Realms,
                    Button::sized("menu.online", WIDE_BUTTON_W, BUTTON_H),
                )
                .with_button(
                    Id::Mods,
                    Button::sized("melon.mods.title", HALF_BUTTON_W, BUTTON_H),
                )
                .with_button(
                    Id::Friends,
                    Button::icon("", |a| a.friends_icon, ICON_SIZE).with_icon_size(16.0),
                )
                .with_button(
                    Id::Language,
                    Button::icon("", |a| a.language_icon, ICON_SIZE),
                )
                .with_button(
                    Id::Accessibility,
                    Button::icon("", |a| a.accessibility_icon, ICON_SIZE),
                )
                .with_button(
                    Id::Options,
                    Button::sized("menu.options", HALF_BUTTON_W, BUTTON_H),
                )
                .with_button(
                    Id::Quit,
                    Button::sized("menu.quit", HALF_BUTTON_W, BUTTON_H),
                ),
            mouse: (0.0, 0.0),
            splash_text: {
                // `Minecraft.getUser()`: the account the game plays as.
                let user = melon_net::Identity::stored(ctx.account_dir);
                let today = melon_net::singleplayer::datetime::now();
                splash::pick_splash(splashes, Some(user.username()), (today.month, today.day))
                    .unwrap_or_default()
            },
            splash_start: Instant::now(),
            version: version_text(ctx.lang.get("melon.version_suffix")),
            friends: FriendsButton::default(),
            mods: mods::any_enabled(ctx.game_dir),
            realms: RealmsNotificationsScreen::new(),
            realms_disabled: None,
        }
    }
}

impl Screen for TitleScreen {
    /// `TitleScreen.extractBackground`: the panorama as it is.
    fn blurs_background(&self) -> bool {
        false
    }

    fn is_world_exit(&self, _integrated: bool) -> bool {
        true
    }

    fn resize(&mut self, ctx: &ScreenContext) {
        let (width, height) = ctx.size();
        let center = width / 2.0;
        let left = center - WIDE_BUTTON_W / 2.0;
        let mut top = quarter(height) + 48.0;
        self.widgets.column(
            &[Id::Singleplayer, Id::Multiplayer, Id::Realms],
            left,
            top,
            SPACING,
        );
        self.widgets.set_visible(Id::Mods, self.mods);
        if self.mods {
            let realms_y = top + SPACING * 2.0;
            self.widgets.button_mut(Id::Realms).w = HALF_BUTTON_W;
            self.widgets.set_position(Id::Mods, center + 2.0, realms_y);
        } else {
            self.widgets.button_mut(Id::Realms).w = WIDE_BUTTON_W;
        }
        top += SPACING * 3.0;

        let icons_w = ICON_SIZE * 3.0 + ICON_GAP * 2.0;
        self.widgets.row(
            &[Id::Friends, Id::Language, Id::Accessibility],
            center - icons_w / 2.0,
            top,
            ICON_GAP,
        );
        top += SPACING;

        self.widgets.set_position(Id::Options, left, top);
        self.widgets.set_position(Id::Quit, center + 2.0, top);

        // `realmsNotificationsScreen.init`; `added` the first time.
        let first = self.realms.session().is_none();
        self.realms.init(ctx);
        if first {
            self.realms.added();
        }
    }

    /// Mods may have been switched on or off meanwhile (the launcher writes `mods.json`).
    fn on_resume(&mut self, ctx: &ScreenContext) {
        // `TitleScreen.added`.
        self.realms.added();
        let mods = mods::any_enabled(ctx.game_dir);
        if mods != self.mods {
            self.mods = mods;
            self.resize(ctx);
        }
    }

    /// `TitleScreen.tick`: the friends button follows the friends state.
    fn tick(&mut self) {
        let available = self.friends.refresh();
        self.widgets.set_enabled(Id::Friends, available);
        // `createNormalMenuOptions`: Realms is on while multiplayer is allowed.
        self.realms_disabled =
            multiplayer_disabled_reason(melon_net::friends::user_properties().as_ref());
        self.widgets
            .set_enabled(Id::Realms, self.realms_disabled.is_none());
        self.realms.tick();
    }

    fn on_mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = (x, y);
        self.widgets.hover(x, y);
    }

    fn on_click(&mut self, x: f32, y: f32, ctx: &ScreenContext) -> ScreenAction {
        let Some(id) = self.widgets.click(x, y) else {
            return ScreenAction::None;
        };
        ctx.click();
        press(id, ctx)
    }

    fn on_text_event(&mut self, event: TextEvent, ctx: &ScreenContext) -> ScreenAction {
        match self.widgets.key(&event) {
            KeyResult::Pressed(id) => {
                ctx.click();
                press(id, ctx)
            }
            _ => ScreenAction::None,
        }
    }

    /// Menu contents only.
    fn draw(&self, ui: &mut Ui, ctx: &ScreenContext) {
        let (width, height) = (ui.width, ui.height);
        let assets = ui.assets;
        let logo_x = (width / 2.0 - 128.0).round();
        ui.draw_list.push_rect(
            assets.logo,
            [logo_x, 30.0, 256.0, 44.0],
            [0.0, 0.0, 1.0, 44.0 / 64.0],
            [1.0; 4],
        );
        let edition_x = (width / 2.0 - 64.0).round();
        ui.draw_list.push_rect(
            assets.edition,
            [edition_x, 67.0, 128.0, 14.0],
            [0.0, 0.0, 1.0, 14.0 / 16.0],
            [1.0; 4],
        );

        if !self.splash_text.is_empty() && !ctx.config.toggles.on(Toggle::HideSplashTexts) {
            let text_width = ui.text_width(&self.splash_text);
            let elapsed_ms = self.splash_start.elapsed().as_millis();
            let transform = splash::transform(width, text_width, elapsed_ms);
            assets.font.push_text_transformed(
                ui.draw_list,
                &assets.font_textures,
                &self.splash_text,
                &transform,
                [-text_width / 2.0, -8.0],
                [1.0, 1.0, 0.0, 1.0],
            );
        }

        self.widgets.draw(ui);
        self.realms
            .draw(ui, Widget::rect(self.widgets.button(Id::Realms)));

        ui.text(&self.version, 2.0, height - 10.0, [1.0; 4]);
        let credit = ui.tr("melon.credit");
        let credit_w = ui.text_width(credit);
        ui.text(
            credit,
            width - credit_w - 2.0,
            height - 10.0,
            [0.7, 0.7, 0.7, 1.0],
        );

        self.friends
            .draw(ui, self.widgets.button(Id::Friends), self.mouse);
        draw_draft_icon(
            ui,
            self.widgets.button(Id::Quit),
            self.mouse,
            "menu.disconnect.draft_report.tooltip",
            |_| true,
        );
        for (id, key) in [
            (Id::Language, "options.language.tooltip"),
            (Id::Accessibility, "options.accessibility.tooltip"),
        ] {
            let button = self.widgets.button(id);
            if button.hovered {
                let text = ui.tr(key).to_owned();
                ui.widget_tooltip(&text, self.mouse, Widget::rect(button));
            }
        }
        let realms = Widget::rect(self.widgets.button(Id::Realms));
        if let Some(reason) = self.realms_disabled
            && realms.contains(self.mouse.0, self.mouse.1)
        {
            let text = ui.tr(reason);
            ui.widget_tooltip(text, self.mouse, realms);
        }
    }

    fn refresh_lang(&mut self, lang: &melon_assets::i18n::Lang) {
        self.version = version_text(lang.get("melon.version_suffix"));
    }

    fn cursor(&self) -> CursorKind {
        self.widgets.cursor().unwrap_or_default()
    }

    fn friends_role(&self) -> FriendsRole {
        FriendsRole::Host
    }
}

/// What each button opens.
fn press(id: Id, ctx: &ScreenContext) -> ScreenAction {
    match id {
        Id::Singleplayer if singleplayer::list_worlds(ctx.game_dir).is_empty() => {
            ScreenAction::open(CreateWorldScreen::new_create(ctx))
        }
        Id::Singleplayer => ScreenAction::open(SingleplayerScreen::new(ctx)),
        Id::Multiplayer => ScreenAction::open(MultiplayerScreen::new(ctx)),
        // `TitleScreen.realmsButtonClicked`.
        Id::Realms => ScreenAction::Open(RealmsMainScreen::open(ctx, true)),
        Id::Mods => ScreenAction::open(ModsScreen::new(ctx)),
        Id::Options => ScreenAction::open(OptionsScreen::new(ctx)),
        // `DraftIconButton`: a draft report asks first, then quits to the title.
        Id::Quit => draft_report_handled(&Feed::default(), true, ctx, |_| ScreenAction::Quit),
        Id::Friends => friends::open(true).unwrap_or(ScreenAction::None),
        Id::Language => ScreenAction::open(LanguageScreen::new(ctx)),
        Id::Accessibility => ScreenAction::open(accessibility_options_screen(ctx)),
    }
}
