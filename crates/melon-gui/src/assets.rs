//! Every GUI sprite plus the font, uploaded once at startup.

use crate::sprite::GuiSprite;
use crate::text::font::{DYNAMIC_PAGE, Font, Glyphs};
use crate::widgets::button::{ButtonTextures, TabTextures};
use crate::widgets::row_icon::{Arrow, RowIconSprites};
use crate::widgets::slider::SliderTextures;
use melon_assets::assets::Assets;
use melon_base::gfx::TextureId;
use melon_render::Resources;

/// `ServerSelectionList`'s sprites: the status bars and the icon overlays.
pub struct ServerListSprites {
    /// `ping_1` (worst) to `ping_5` (best).
    pub ping: [GuiSprite; 5],
    /// The five `pinging_*` frames, played while waiting for an answer.
    pub pinging: [GuiSprite; 5],
    pub incompatible: GuiSprite,
    pub unreachable: GuiSprite,
    /// The arrows over a hovered server: join, move up, move down.
    pub row: RowIconSprites,
    /// `textures/misc/unknown_server.png`: the icon of a server without one.
    pub unknown_server: TextureId,
}

/// The two nine-slices every tooltip is drawn with.
#[derive(Clone, Copy)]
pub struct TooltipSprites {
    pub background: GuiSprite,
    pub frame: GuiSprite,
}

impl TooltipSprites {
    /// Both sprites, or `None` if either is missing.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> Option<Self> {
        let background = load(
            renderer,
            assets,
            "minecraft:gui/sprites/tooltip/background.png",
        );
        let frame = load(renderer, assets, "minecraft:gui/sprites/tooltip/frame.png");
        Some(Self {
            background: background.ok()?,
            frame: frame.ok()?,
        })
    }
}

pub struct GuiAssets {
    pub button_textures: ButtonTextures,
    pub logo: TextureId,
    pub edition: TextureId,
    pub language_icon: GuiSprite,
    pub accessibility_icon: GuiSprite,
    pub friends_icon: GuiSprite,
    /// `PauseScreen`'s three other `SpriteIconButton` sprites.
    pub bug_icon: GuiSprite,
    pub feedback_icon: GuiSprite,
    pub other_players_icon: GuiSprite,
    /// `RealmsNotificationsScreen.TRIAL_AVAILABLE_SPRITE`.
    pub realms_trial_icon: GuiSprite,
    /// `LockIconButton`'s sprites: locked, unlocked; each plain, highlighted, disabled.
    pub lock_icons: [[GuiSprite; 3]; 2],
    pub white: TextureId,
    pub text_field: GuiSprite,
    pub text_field_highlighted: GuiSprite,
    pub list_background: TextureId,
    pub header_separator: TextureId,
    pub footer_separator: TextureId,
    pub scroller: GuiSprite,
    pub scroller_background: GuiSprite,
    /// `TooltipRenderUtil`'s `tooltip/background` and `tooltip/frame`.
    pub tooltip: Option<TooltipSprites>,
    /// `MenuTabBar` tab sprites (Create World's header).
    pub tab_textures: TabTextures,
    /// `AbstractSliderButton`'s track and handle.
    pub slider_textures: SliderTextures,
    /// `Checkbox`'s `widget/checkbox[_selected][_highlighted]`, chosen as a
    /// tab's are: selected or not, focused or not.
    pub checkbox: TabTextures,
    /// `DialogScreen.WARNING_BUTTON_SPRITES`: `dialog/warning_button*`.
    pub dialog_warning: ButtonTextures,
    /// The toasts' `toast/*` sprites.
    pub toasts: crate::toast::ToastSprites,
    /// The social interactions and report screens' sprites.
    pub social: crate::screens::reporting::ui::SocialSprites,
    /// The friends screens' sprites.
    pub friends: crate::screens::friends::FriendsSprites,
    pub server_list: ServerListSprites,
    /// The arrows over a hovered world (`world_list/join`).
    pub world_row: RowIconSprites,
    /// The arrows of a pack list (`transferable_list/*`): select, move.
    pub pack_row: RowIconSprites,
    /// The selected side's arrows.
    pub pack_selected_row: RowIconSprites,
    pub font: Font,
    pub font_textures: Vec<TextureId>,
    /// Controller and keyboard glyphs; empty until the client loads the
    /// sets of the controllers connected.
    pub pad_glyphs: crate::pad_glyphs::PadGlyphs,
    /// Where the textures of `object` sprites are looked up.
    assets_root: Option<std::path::PathBuf>,
}

impl GuiAssets {
    pub fn glyphs(&self) -> Glyphs<'_> {
        Glyphs {
            font: &self.font,
            pages: &self.font_textures,
            white: self.white,
        }
    }

    /// Before a frame is drawn.
    pub fn sync_font(&mut self, renderer: &mut dyn Resources) {
        self.sync_objects(renderer);
        let work = self.font.bake_pending();
        if work.is_empty() {
            return;
        }
        for _ in 0..work.new_pages {
            let blank = image::RgbaImage::new(DYNAMIC_PAGE, DYNAMIC_PAGE);
            match renderer.load_texture(&blank) {
                Ok(id) => self.font_textures.push(id),
                Err(e) => {
                    melon_base::warn!("font: Unifont page: {e:#}");
                    self.font_textures.push(self.white);
                }
            }
        }
        for write in work.writes {
            if let Some(&texture) = self.font_textures.get(write.page) {
                renderer.update_texture(texture, 0, write.x, write.y, write.image);
            }
        }
    }

    /// The atlas sprites `object` components in the last frame's text asked for.
    fn sync_objects(&mut self, renderer: &mut dyn Resources) {
        use crate::text::objects::{ObjectQuads, sprite_image};
        use melon_protocol::component::ObjectInfo;
        for info in self.font.take_wanted_objects() {
            let ObjectInfo::Atlas(sprite) = &info else {
                continue;
            };
            let image = self
                .assets_root
                .as_deref()
                .and_then(|root| sprite_image(root, sprite))
                .unwrap_or_else(melon_assets::assets::missing_texture);
            let quads = renderer.load_texture(&image).ok().map(ObjectQuads::whole);
            self.font.set_object(info, quads);
        }
    }

    /// Every GUI sprite plus the font, uploaded once.
    ///
    /// # Errors
    ///
    /// When a sprite or the font is missing from the packs or can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let mut font = Font::load(assets, "minecraft:default")?;
        font.white = renderer.white_texture();

        let logo = standalone(renderer, assets, "minecraft:gui/title/minecraft.png")?;
        let edition = standalone(renderer, assets, "minecraft:gui/title/edition.png")?;
        // `gui/sprites/<name>.png`.
        let sprite = |renderer: &mut dyn Resources, name: &str| {
            GuiSprite::load(
                renderer,
                assets,
                &format!("minecraft:gui/sprites/{name}.png"),
            )
        };
        let lock = |states: ButtonTextures| [states.normal, states.highlighted, states.disabled];
        let lock_icons = [
            lock(button_states(renderer, assets, "widget/locked_button")?),
            lock(button_states(renderer, assets, "widget/unlocked_button")?),
        ];
        let tiled = |renderer: &mut dyn Resources, id: &str| {
            renderer.load_texture_tiled(&assets.image(id)?)
        };
        let pack_row = load_row_icons(renderer, assets, "transferable_list", "select", true)?;
        let font_textures = font
            .pages
            .iter()
            .map(|page| renderer.load_texture(page))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Self {
            button_textures: button_states(renderer, assets, "widget/button")?,
            logo,
            edition,
            lock_icons,
            language_icon: sprite(renderer, "icon/language")?,
            accessibility_icon: sprite(renderer, "icon/accessibility")?,
            friends_icon: sprite(renderer, "friends/friends")?,
            bug_icon: sprite(renderer, "pause_menu/bug")?,
            // 26.4 renamed `social_interactions` to `feedback` and replaced
            // `player_reporting` with `other_players`; the old names as fallbacks.
            feedback_icon: GuiSprite::load_first(
                renderer,
                assets,
                &[
                    "minecraft:gui/sprites/pause_menu/feedback.png",
                    "minecraft:gui/sprites/pause_menu/social_interactions.png",
                ],
            )?,
            other_players_icon: GuiSprite::load_first(
                renderer,
                assets,
                &[
                    "minecraft:gui/sprites/pause_menu/other_players.png",
                    "minecraft:gui/sprites/pause_menu/player_reporting.png",
                ],
            )?,
            realms_trial_icon: sprite(renderer, "icon/trial_available")?,
            white: renderer.white_texture(),
            text_field: sprite(renderer, "widget/text_field")?,
            text_field_highlighted: sprite(renderer, "widget/text_field_highlighted")?,
            list_background: tiled(renderer, "minecraft:gui/menu_list_background.png")?,
            header_separator: tiled(renderer, "minecraft:gui/header_separator.png")?,
            footer_separator: tiled(renderer, "minecraft:gui/footer_separator.png")?,
            scroller: sprite(renderer, "widget/scroller")?,
            scroller_background: sprite(renderer, "widget/scroller_background")?,
            tooltip: TooltipSprites::load(renderer, assets),
            tab_textures: load_tabs(renderer, assets)?,
            slider_textures: load_sliders(renderer, assets)?,
            checkbox: load_checkbox(renderer, assets)?,
            dialog_warning: button_states(renderer, assets, "dialog/warning_button")?,
            toasts: crate::toast::ToastSprites::load(renderer, assets)?,
            social: crate::screens::reporting::ui::SocialSprites::load(renderer, assets)?,
            friends: crate::screens::friends::FriendsSprites::load(renderer, assets)?,
            server_list: load_server_list(renderer, assets)?,
            world_row: load_row_icons(renderer, assets, "world_list", "join", false)?,
            pack_selected_row: RowIconSprites {
                primary: load_arrow(renderer, assets, "transferable_list", "unselect")?,
                up: pack_row.up,
                down: pack_row.down,
            },
            pack_row,
            font,
            font_textures,
            pad_glyphs: crate::pad_glyphs::PadGlyphs::default(),
            assets_root: Some(assets.root().to_path_buf()),
        })
    }
}

/// A button's `gui/sprites/<name>.png`, and its `_highlighted` and `_disabled`.
fn button_states(
    renderer: &mut dyn Resources,
    assets: &Assets,
    name: &str,
) -> anyhow::Result<ButtonTextures> {
    let mut state = |suffix: &str| {
        GuiSprite::load(
            renderer,
            assets,
            &format!("minecraft:gui/sprites/{name}{suffix}.png"),
        )
    };
    Ok(ButtonTextures {
        normal: state("")?,
        highlighted: state("_highlighted")?,
        disabled: state("_disabled")?,
    })
}

fn load(renderer: &mut dyn Resources, assets: &Assets, id: &str) -> anyhow::Result<GuiSprite> {
    GuiSprite::load(renderer, assets, id)
}

/// A texture of its own rather than a sprite (`gui/title/*`).
fn standalone(
    renderer: &mut dyn Resources,
    assets: &Assets,
    id: &str,
) -> anyhow::Result<TextureId> {
    let image = assets.image(id)?;
    let (namespace, path) = melon_assets::assets::split_id(id);
    let blur = melon_assets::assets::texture_with_meta(
        assets.root(),
        &format!("{namespace}:{}", path.trim_end_matches(".png")),
    )
    .and_then(|(_, meta)| meta)
    .and_then(|meta| meta["texture"]["blur"].as_bool())
    .unwrap_or(false);
    if blur {
        renderer.load_texture_linear(&image)
    } else {
        renderer.load_texture(&image)
    }
}

/// `MenuTabBar.MenuTabButton.SPRITES`, in `WidgetSprites` order.
fn load_tabs(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<TabTextures> {
    let mut tab = |name: &str| {
        load(
            renderer,
            assets,
            &format!("minecraft:gui/sprites/widget/{name}.png"),
        )
    };
    Ok(TabTextures {
        selected: tab("tab_selected")?,
        normal: tab("tab")?,
        selected_highlighted: tab("tab_selected_highlighted")?,
        highlighted: tab("tab_highlighted")?,
    })
}

/// `Checkbox`'s four sprites.
fn load_checkbox(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<TabTextures> {
    let mut sprite = |name: &str| {
        load(
            renderer,
            assets,
            &format!("minecraft:gui/sprites/widget/{name}.png"),
        )
    };
    Ok(TabTextures {
        normal: sprite("checkbox")?,
        highlighted: sprite("checkbox_highlighted")?,
        selected: sprite("checkbox_selected")?,
        selected_highlighted: sprite("checkbox_selected_highlighted")?,
    })
}

fn load_sliders(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<SliderTextures> {
    let mut slider = |name: &str| {
        load(
            renderer,
            assets,
            &format!("minecraft:gui/sprites/widget/{name}.png"),
        )
    };
    Ok(SliderTextures {
        track: slider("slider")?,
        track_highlighted: slider("slider_highlighted")?,
        handle: slider("slider_handle")?,
        handle_highlighted: slider("slider_handle_highlighted")?,
    })
}

/// A normal and a highlighted arrow, `<folder>/<name>[_highlighted]`.
fn load_arrow(
    renderer: &mut dyn Resources,
    assets: &Assets,
    folder: &str,
    name: &str,
) -> anyhow::Result<Arrow> {
    let path = |suffix: &str| format!("minecraft:gui/sprites/{folder}/{name}{suffix}.png");
    Ok(Arrow {
        normal: load(renderer, assets, &path(""))?,
        highlighted: load(renderer, assets, &path("_highlighted"))?,
    })
}

/// The arrows of a list row.
fn load_row_icons(
    renderer: &mut dyn Resources,
    assets: &Assets,
    folder: &str,
    primary: &str,
    movable: bool,
) -> anyhow::Result<RowIconSprites> {
    let mut arrow = |name: &str| load_arrow(renderer, assets, folder, name);
    Ok(RowIconSprites {
        primary: arrow(primary)?,
        up: if movable {
            Some(arrow("move_up")?)
        } else {
            None
        },
        down: if movable {
            Some(arrow("move_down")?)
        } else {
            None
        },
    })
}

fn load_server_list(
    renderer: &mut dyn Resources,
    assets: &Assets,
) -> anyhow::Result<ServerListSprites> {
    let sprite = |renderer: &mut dyn Resources, name: &str| {
        load(
            renderer,
            assets,
            &format!("minecraft:gui/sprites/server_list/{name}.png"),
        )
    };
    let frames = |renderer: &mut dyn Resources, prefix: &str| -> anyhow::Result<[GuiSprite; 5]> {
        let mut frame = |n: u32| sprite(renderer, &format!("{prefix}_{n}"));
        Ok([frame(1)?, frame(2)?, frame(3)?, frame(4)?, frame(5)?])
    };
    Ok(ServerListSprites {
        ping: frames(renderer, "ping")?,
        pinging: frames(renderer, "pinging")?,
        incompatible: sprite(renderer, "incompatible")?,
        unreachable: sprite(renderer, "unreachable")?,
        row: load_row_icons(renderer, assets, "server_list", "join", true)?,
        unknown_server: renderer.asset_texture(assets, "minecraft:misc/unknown_server.png")?,
    })
}
