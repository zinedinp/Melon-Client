//! What a server-opened menu's screen draws and does beyond its slots.

mod anvil;
mod beacon;
mod brewing;
mod cartography;
mod enchantment;
mod furnace;
mod grindstone;
mod loom;
mod merchant;
mod mount;
pub mod scroll;
mod smithing;
mod stonecutter;

use pumpkin_data::item_stack::ItemStack;

use super::container_input::MouseButtonKind;
use super::{OverlayAction, OverlayContext, OverlayDraw};
use crate::nav::{Direction, GroupHint, Node, Role};
use crate::screen::TextEvent;
use crate::sprite::GuiSprite;
use crate::text::font::Font;
use crate::widgets::{Rect, tooltip};
use melon_assets::assets::Assets;
use melon_base::gfx::TextureId;
use melon_core::math::argb;
use melon_render::Resources;
use melon_settings::input::InputBind;
use melon_world::inventory::{ContainerKind, OpenContainer};
use melon_world::item_model::StackKey;
use miraculix::cast::Cast;

/// Where the panel is on screen and where the mouse is, for drawing and clicks.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    pub left: f32,
    pub top: f32,
    pub cursor: (f32, f32),
}

impl Frame {
    /// The mouse in panel coordinates.
    #[must_use]
    pub fn local(&self) -> (f32, f32) {
        (self.cursor.0 - self.left, self.cursor.1 - self.top)
    }

    /// Whether the mouse is in the `w` x `h` rectangle at `(x, y)` of the panel.
    pub(crate) fn hovers(&self, x: f32, y: f32, w: f32, h: f32) -> bool {
        let (mx, my) = self.local();
        mx >= x && my >= y && mx < x + w && my < y + h
    }
}

/// What a screen draws with.
pub(crate) struct MenuDraw<'m, 'a> {
    pub ui: &'m mut OverlayDraw<'a>,
    pub sprites: &'a MenuSprites,
    pub menu: &'a OpenContainer,
    pub frame: Frame,
}

impl MenuDraw<'_, '_> {
    /// `sprite` at `(x, y)` of the panel, `w` x `h`.
    pub(crate) fn sprite(&mut self, sprite: &GuiSprite, x: f32, y: f32, w: f32, h: f32) {
        sprite.draw(
            self.ui.draw_list,
            self.frame.left + x,
            self.frame.top + y,
            w,
            h,
        );
    }

    /// The part of `sprite` (`sprite_size` big) from `tex` on, `w` x `h`
    pub(crate) fn sprite_part(
        &mut self,
        sprite: &GuiSprite,
        sprite_size: [f32; 2],
        tex: [f32; 2],
        at: (f32, f32),
        size: (f32, f32),
    ) {
        sprite.draw_region(
            self.ui.draw_list,
            sprite_size,
            tex,
            [
                self.frame.left + at.0,
                self.frame.top + at.1,
                size.0,
                size.1,
            ],
        );
    }

    /// Styled label, default `color` (`0xAARRGGBB`) for runs without their own.
    pub(crate) fn styled(&mut self, text: &crate::text::StyledText, x: f32, y: f32, color: u32) {
        let rgb = [
            ((color >> 16) & 0xFF).nearest_as::<f32>() / 255.0,
            ((color >> 8) & 0xFF).nearest_as::<f32>() / 255.0,
            (color & 0xFF).nearest_as::<f32>() / 255.0,
        ];
        let mut paint = self.ui.painter.paint(rgb);
        paint.shadow = false;
        crate::text::draw(
            self.ui.draw_list,
            &paint,
            text,
            self.frame.left + x,
            self.frame.top + y,
        );
    }

    /// [`crate::text::width`] of styled text.
    pub(crate) fn styled_width(&self, text: &crate::text::StyledText) -> f32 {
        crate::text::width(self.ui.painter.font, text)
    }

    /// A flat grey label like the container screens' (`text(..., false)`).
    pub(crate) fn text(&mut self, text: &str, x: f32, y: f32, color: u32) {
        self.ui.painter.font.push_text_flat(
            self.ui.draw_list,
            self.ui.painter.font_textures,
            text,
            self.frame.left + x,
            self.frame.top + y,
            argb(color),
        );
    }

    /// [`Self::text`] with the drop shadow (`text(..., true)`).
    pub(crate) fn text_shadowed(&mut self, text: &str, x: f32, y: f32, color: u32) {
        self.ui.painter.font.push_text(
            self.ui.draw_list,
            self.ui.painter.font_textures,
            text,
            self.frame.left + x,
            self.frame.top + y,
            argb(color),
        );
    }

    /// The width `text` takes.
    pub(crate) fn text_width(&self, text: &str) -> f32 {
        self.ui.painter.font.text_width(text)
    }

    /// A rectangle of the panel filled with `color` (`0xAARRGGBB`).
    pub(crate) fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, color: u32) {
        self.ui.draw_list.push_fill(
            self.ui.painter.white,
            self.frame.left + x,
            self.frame.top + y,
            w,
            h,
            argb(color),
        );
    }

    /// A tooltip of styled `lines` at the mouse.
    pub(crate) fn tooltip_styled(&mut self, lines: &[crate::text::StyledText]) {
        self.ui
            .painter
            .tooltip_lines(self.ui.draw_list, lines, self.frame.cursor, self.ui.size);
    }

    /// A tooltip of plain `lines` at the mouse.
    pub(crate) fn tooltip(&mut self, lines: &[String]) {
        let lines: Vec<_> = lines
            .iter()
            .map(|line| crate::text::StyledText::plain(line))
            .collect();
        self.ui
            .painter
            .tooltip_lines(self.ui.draw_list, &lines, self.frame.cursor, self.ui.size);
    }

    /// A tooltip of `text` at the widget `rect` of the panel, for the keys' focus.
    pub(crate) fn focus_tooltip(&mut self, text: &str, rect: Rect) {
        let Frame { left, top, .. } = self.frame;
        let rect = Rect::new(left + rect.x, top + rect.y, rect.w, rect.h);
        let lines = [crate::text::StyledText::plain(text)];
        let (painter, screen) = (self.ui.painter, self.ui.size);
        let block = tooltip::size(&painter.paint(crate::text::colors::WHITE), &lines);
        let mouse = tooltip::mouse_for(tooltip::at_widget(rect, block, screen));
        painter.tooltip_lines(self.ui.draw_list, &lines, mouse, screen);
    }

    /// Clips what is drawn until [`Self::unclip`] to `rect` of the panel.
    pub(crate) fn clip(&mut self, rect: Rect) {
        let Frame { left, top, .. } = self.frame;
        self.ui
            .draw_list
            .set_scissor(Some([left + rect.x, top + rect.y, rect.w, rect.h]));
    }

    pub(crate) fn unclip(&mut self) {
        self.ui.draw_list.set_scissor(None);
    }

    /// `stack`'s icon alone at `(x, y)` of the panel (`fakeItem`).
    pub(crate) fn icon(&mut self, stack: &(impl StackKey + ?Sized), x: f32, y: f32) {
        self.ui.painter.stack_with_count(
            self.ui.draw_list,
            stack,
            self.frame.left + x,
            self.frame.top + y,
            Some(crate::text::StyledText::plain("")),
        );
    }

    /// An item count over the slot at `(x, y)` of the panel.
    pub(crate) fn count(&mut self, count: u8, x: f32, y: f32, always: bool) {
        if count == 1 && !always {
            return;
        }
        let text = crate::text::StyledText::plain(&count.to_string());
        let painter = self.ui.painter;
        let width = crate::text::width(painter.font, &text);
        crate::text::draw(
            self.ui.draw_list,
            &painter.paint(crate::text::colors::WHITE),
            &text,
            self.frame.left + x + 19.0 - 2.0 - width,
            self.frame.top + y + 6.0 + 3.0,
        );
    }

    /// `stack` at `(x, y)` of the panel.
    pub(crate) fn item(&mut self, stack: &(impl StackKey + ?Sized), x: f32, y: f32) {
        self.ui.painter.stack(
            self.ui.draw_list,
            stack,
            self.frame.left + x,
            self.frame.top + y,
        );
    }

    /// A tooltip of `stack` at the mouse.
    pub(crate) fn item_tooltip(&mut self, stack: &ItemStack) {
        let lines = crate::hud::item_slot::tooltip_lines(self.ui.lang, stack);
        self.ui
            .painter
            .tooltip_lines(self.ui.draw_list, &lines, self.frame.cursor, self.ui.size);
    }
}

/// The rest of one menu's screen.
pub(crate) trait MenuScreen {
    /// After the panel, under the slots: bars, buttons, lists.
    fn background(&mut self, _draw: &mut MenuDraw) {}

    /// After the slots and the labels, with the tooltips.
    fn foreground(&mut self, _draw: &mut MenuDraw) {}

    /// A press at `frame.cursor`; `Some` when the screen took it.
    fn press(
        &mut self,
        _frame: Frame,
        _button: MouseButtonKind,
        _ctx: &mut OverlayContext,
    ) -> Option<OverlayAction> {
        None
    }

    /// A client tick: what the screen has to send for changes it noticed.
    fn tick(&mut self, _ctx: &mut OverlayContext) -> Vec<OverlayAction> {
        Vec::new()
    }

    /// The mouse moved with a button held.
    fn drag(&mut self, _frame: Frame, _ctx: &mut OverlayContext) {}

    /// The button went up.
    fn release(&mut self) {}

    /// The wheel, `lines` up; `true` when the screen used it.
    fn wheel(&mut self, _frame: Frame, _lines: f32, _ctx: &mut OverlayContext) -> bool {
        false
    }

    /// A key before the slots see it (a focused text field takes the letters).
    fn key(
        &mut self,
        _bind: Option<&InputBind>,
        _text: &[TextEvent],
        _ctx: &mut OverlayContext,
    ) -> Option<Vec<OverlayAction>> {
        None
    }

    /// `Slot.getNoItemIcon`: what an empty slot shows.
    fn empty_icon(
        &self,
        _slot: usize,
        _menu: &OpenContainer,
        _sprites: &MenuSprites,
    ) -> Option<GuiSprite> {
        None
    }

    /// Stacks the screen shows besides the slots', for baking their icons.
    fn shown_stacks(&self) -> &[ItemStack] {
        &[]
    }

    /// What the keys can focus besides the slots (a recipe, a pattern, a trade,
    /// an option), relative to the panel, with its group: Enter presses it where it
    /// is, as the mouse would. Listed in the same order each time, for
    /// [`Self::nav_scroll`]'s index.
    fn nav_nodes(&self, _menu: &OpenContainer) -> Vec<Node<()>> {
        Vec::new()
    }

    /// The screen's text field, relative to the panel: the confirm button on it
    /// brings up a controller's keyboard.
    fn text_field(&self) -> Option<crate::widgets::Rect> {
        None
    }

    /// An arrow `dir` from node `index` of [`Self::nav_nodes`]: `true` when the
    /// screen scrolled its list instead, the focus staying where it is; `false` when
    /// the arrow moves the focus, over the nodes as they are then.
    fn nav_scroll(&mut self, _index: usize, _dir: Direction, _menu: &OpenContainer) -> bool {
        false
    }
}

/// A button of a menu's screen for the keys, `(x, y)` of the panel, `w` x `h`.
pub(crate) fn nav_button(rect: (f32, f32, f32, f32), role: Role, part: u16) -> Node<()> {
    Node::new(
        (),
        Rect::new(rect.0, rect.1, rect.2, rect.3),
        GroupHint::Role { role, part },
    )
}

/// Which row of a list `rows` tall `index` is in, `columns` to a row: whether an arrow
/// `dir` from it leaves the list over its top or bottom edge, and which way
/// (`1.0` up, as the wheel goes).
pub(crate) fn scroll_edge(
    index: usize,
    columns: usize,
    rows: usize,
    dir: Direction,
) -> Option<f32> {
    let row = index / columns;
    match dir {
        Direction::Up if row == 0 => Some(1.0),
        Direction::Down if row + 1 >= rows => Some(-1.0),
        _ => None,
    }
}

/// The screen of a menu, if it has more than slots.
pub(crate) fn screen_for(kind: ContainerKind) -> Option<Box<dyn MenuScreen>> {
    match kind {
        ContainerKind::Furnace | ContainerKind::BlastFurnace | ContainerKind::Smoker => {
            Some(Box::new(furnace::FurnaceScreen::new(kind)))
        }
        ContainerKind::Stonecutter => Some(Box::new(stonecutter::StonecutterScreen::default())),
        ContainerKind::Anvil => Some(Box::new(anvil::AnvilScreen::default())),
        ContainerKind::Grindstone => Some(Box::new(grindstone::GrindstoneScreen)),
        ContainerKind::Smithing => Some(Box::new(smithing::SmithingScreen)),
        ContainerKind::Cartography => Some(Box::new(cartography::CartographyScreen)),
        ContainerKind::Brewing => Some(Box::new(brewing::BrewingScreen)),
        ContainerKind::Beacon => Some(Box::new(beacon::BeaconScreen::default())),
        ContainerKind::Merchant => Some(Box::new(merchant::MerchantScreen::default())),
        ContainerKind::Enchantment => Some(Box::new(enchantment::EnchantmentScreen)),
        ContainerKind::Loom => Some(Box::new(loom::LoomScreen::default())),
        ContainerKind::Mount { columns, look } => {
            Some(Box::new(mount::MountScreen { columns, look }))
        }
        _ => None,
    }
}

/// The Standard Galactic Alphabet.
pub(crate) struct Galactic {
    pub font: Font,
    pub pages: Vec<TextureId>,
}

impl Galactic {
    fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let mut font = Font::load(assets, "minecraft:alt")?;
        font.white = renderer.white_texture();
        let pages = font
            .pages
            .iter()
            .map(|page| renderer.load_texture(page))
            .collect::<anyhow::Result<Vec<_>>>()?;
        Ok(Self { font, pages })
    }
}

/// The sprites the menu screens draw, loaded with the container sheets.
pub struct MenuSprites {
    furnace: furnace::Sprites,
    stonecutter: stonecutter::Sprites,
    anvil: anvil::Sprites,
    grindstone: grindstone::Sprites,
    mount: mount::Sprites,
    smithing: smithing::Sprites,
    cartography: cartography::Sprites,
    brewing: brewing::Sprites,
    beacon: beacon::Sprites,
    merchant: merchant::Sprites,
    enchantment: enchantment::Sprites,
    loom: loom::Sprites,
    galactic: Galactic,
}

impl MenuSprites {
    /// The menus' sprites, uploaded.
    ///
    /// # Errors
    ///
    /// When one is missing from the packs or can't be uploaded.
    pub fn load(renderer: &mut dyn Resources, assets: &Assets) -> anyhow::Result<Self> {
        let mut load = Loader { renderer, assets };
        Ok(Self {
            furnace: furnace::Sprites::load(&mut load)?,
            stonecutter: stonecutter::Sprites::load(&mut load)?,
            anvil: anvil::Sprites::load(&mut load)?,
            grindstone: grindstone::Sprites::load(&mut load)?,
            mount: mount::Sprites::load(&mut load)?,
            smithing: smithing::Sprites::load(&mut load)?,
            cartography: cartography::Sprites::load(&mut load)?,
            brewing: brewing::Sprites::load(&mut load)?,
            beacon: beacon::Sprites::load(&mut load)?,
            merchant: merchant::Sprites::load(&mut load)?,
            enchantment: enchantment::Sprites::load(&mut load)?,
            loom: loom::Sprites::load(&mut load)?,
            galactic: Galactic::load(load.renderer, load.assets)?,
        })
    }
}

/// Loads `gui/sprites/container/<name>.png`.
struct Loader<'a> {
    renderer: &'a mut dyn Resources,
    assets: &'a Assets,
}

impl Loader<'_> {
    /// `entity/<name>`, a texture of the entity sheets.
    fn entity(&mut self, name: &str) -> anyhow::Result<GuiSprite> {
        GuiSprite::load(
            self.renderer,
            self.assets,
            &format!("minecraft:entity/{name}.png"),
        )
    }

    /// `gui/sprites/widget/<name>`, the button sprites a screen reuses.
    fn widget(&mut self, name: &str) -> anyhow::Result<GuiSprite> {
        GuiSprite::load(
            self.renderer,
            self.assets,
            &format!("minecraft:gui/sprites/widget/{name}.png"),
        )
    }

    /// `mob_effect/<name>`, a status effect's icon.
    fn effect(&mut self, name: &str) -> anyhow::Result<GuiSprite> {
        GuiSprite::load(
            self.renderer,
            self.assets,
            &format!("minecraft:mob_effect/{name}.png"),
        )
    }

    fn sprite(&mut self, name: &str) -> anyhow::Result<GuiSprite> {
        GuiSprite::load(
            self.renderer,
            self.assets,
            &format!("minecraft:gui/sprites/container/{name}.png"),
        )
    }
}

#[cfg(test)]
mod nav_tests {
    use super::*;

    #[test]
    fn arrows_scroll_a_list_only_past_its_first_or_last_row() {
        // A 4 x 3 grid: the top row goes up, the bottom row down.
        assert_eq!(scroll_edge(2, 4, 3, Direction::Up), Some(1.0));
        assert_eq!(scroll_edge(6, 4, 3, Direction::Up), None);
        assert_eq!(scroll_edge(9, 4, 3, Direction::Down), Some(-1.0));
        assert_eq!(scroll_edge(5, 4, 3, Direction::Down), None);
        assert_eq!(scroll_edge(0, 4, 3, Direction::Left), None);
        // A column of trades.
        assert_eq!(scroll_edge(6, 1, 7, Direction::Down), Some(-1.0));
    }

    #[test]
    fn a_menu_button_is_a_node_of_its_role() {
        let node = nav_button((60.0, 14.0, 108.0, 19.0), Role::BetweenInputOutput, 0);
        assert_eq!(node.rect, Rect::new(60.0, 14.0, 108.0, 19.0));
        assert_eq!(node.group, GroupHint::role(Role::BetweenInputOutput));
        assert!(node.enabled);
    }
}
