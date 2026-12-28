//! `MerchantScreen`.

use pumpkin_data::item_stack::ItemStack;

use super::scroll::ScrollArea;
use super::{Frame, Loader, MenuDraw, MenuScreen, nav_button};
use crate::hud::item_slot;
use crate::nav::{Direction, Node, Role};
use crate::overlay::container_input::MouseButtonKind;
use crate::overlay::{OverlayAction, OverlayContext};
use crate::screen::TextEvent;
use crate::sprite::GuiSprite;
use crate::widgets::Rect;
use melon_assets::i18n::Lang;
use melon_settings::input::{Action, InputBind};
use melon_world::inventory::OpenContainer;
use melon_world::inventory::merchant::{self, Offer};
use miraculix::cast::Cast;

/// The scrolled list, its bar on the right of it (`createScrollableLayout`).
const AREA: Rect = Rect {
    x: 5.0,
    y: 18.0,
    w: 95.0,
    h: 139.0,
};
/// A trade's button, which is also how far the wheel goes (`scrollRate`).
const BUTTON: (f32, f32) = (88.0, 20.0);
const BAR_WIDTH: f32 = 6.0;
const THUMB: f32 = 27.0;
/// Where in its button a trade's costs and result are.
const COST_A: f32 = 5.0;
const COST_B: f32 = 35.0;
const RESULT: f32 = 68.0;
const LABEL: u32 = 0xFF40_4040;

#[derive(Clone, Copy)]
pub(super) struct Sprites {
    button: GuiSprite,
    button_highlighted: GuiSprite,
    scroller: GuiSprite,
    scroller_disabled: GuiSprite,
    out_of_stock: GuiSprite,
    xp_background: GuiSprite,
    xp_current: GuiSprite,
    xp_result: GuiSprite,
    arrow: GuiSprite,
    arrow_out_of_stock: GuiSprite,
    discount: GuiSprite,
}

impl Sprites {
    pub(super) fn load(load: &mut Loader) -> anyhow::Result<Self> {
        Ok(Self {
            button: load.widget("button")?,
            button_highlighted: load.widget("button_highlighted")?,
            scroller: load.sprite("villager/scroller")?,
            scroller_disabled: load.sprite("villager/scroller_disabled")?,
            out_of_stock: load.sprite("villager/out_of_stock")?,
            xp_background: load.sprite("villager/experience_bar_background")?,
            xp_current: load.sprite("villager/experience_bar_current")?,
            xp_result: load.sprite("villager/experience_bar_result")?,
            arrow: load.sprite("villager/trade_arrow")?,
            arrow_out_of_stock: load.sprite("villager/trade_arrow_out_of_stock")?,
            discount: load.sprite("villager/discount_strikethrough")?,
        })
    }
}

pub(super) struct MerchantScreen {
    /// `selectedOfferIndex`.
    selected: usize,
    /// `hasSelectedTrade`: the repeat key has something to repeat.
    picked: bool,
    scroll: ScrollArea,
}

impl Default for MerchantScreen {
    fn default() -> Self {
        Self {
            selected: 0,
            picked: false,
            scroll: ScrollArea::new(AREA.h, THUMB),
        }
    }
}

fn offers(menu: &OpenContainer) -> &[Offer] {
    menu.trades.as_ref().map_or(&[], |t| &t.offers)
}

/// How tall `count` trades are.
fn height(count: usize) -> f32 {
    count.nearest_as::<f32>() * BUTTON.1
}

/// Whether the mouse is in the list or on its bar.
fn in_area(frame: Frame) -> bool {
    frame.hovers(AREA.x, AREA.y, AREA.w, AREA.h)
}

/// `isOverScrollbar`.
fn on_bar(frame: Frame) -> bool {
    in_area(frame) && frame.local().0 >= AREA.right() - BAR_WIDTH
}

impl MerchantScreen {
    /// Where trade `index` is on the panel, scrolled.
    fn button(&self, index: usize) -> Rect {
        let y = AREA.y + height(index) - self.scroll.offset();
        Rect::new(AREA.x, y, BUTTON.0, BUTTON.1)
    }

    /// The trade under the mouse, of `count`: only what shows can be hit.
    fn hovered(&self, frame: Frame, count: usize) -> Option<usize> {
        if !in_area(frame) {
            return None;
        }
        (0..count).find(|&index| {
            let button = self.button(index);
            frame.hovers(button.x, button.y, button.w, button.h)
        })
    }

    /// `selectTrade`.
    fn select(&mut self, index: usize) -> OverlayAction {
        self.selected = index;
        self.picked = true;
        OverlayAction::SelectTrade(index).with_sound(crate::overlay::CLICK)
    }

    /// `tryRepeatTrade`.
    fn repeat(&mut self) -> Option<OverlayAction> {
        self.picked.then(|| self.select(self.selected))
    }

    /// `mouseClicked`, over `count` trades: the repeat key first, should it be a mouse
    /// button; only the left one presses a trade or takes the bar.
    fn click(
        &mut self,
        frame: Frame,
        button: MouseButtonKind,
        repeat: &InputBind,
        count: usize,
    ) -> Option<OverlayAction> {
        if repeat.name() == button.bind_name()
            && let Some(action) = self.repeat()
        {
            return Some(action);
        }
        if button != MouseButtonKind::Left {
            return None;
        }
        if on_bar(frame) && self.scroll.scrollable(height(count)) {
            self.scroll.grab(frame.cursor.1);
            return Some(OverlayAction::None);
        }
        self.hovered(frame, count).map(|index| self.select(index))
    }

    /// `TradeOfferButton.extractContents`, with the button's top left at `(x, y)`.
    fn draw_offer(draw: &mut MenuDraw, offer: &Offer, (x, y): (f32, f32)) {
        let sprites = draw.sprites.merchant;
        let y = y + 1.0;
        let (base, cost) = (offer.base_cost_a.item_count, offer.cost_a_count());
        draw.icon(&offer.base_cost_a, x + COST_A, y);
        if base == cost {
            draw.count(cost, x + COST_A, y, false);
        } else {
            draw.count(base, x + COST_A, y, true);
            draw.count(cost, x + COST_A + 14.0, y, true);
            draw.sprite(&sprites.discount, x + COST_A + 7.0, y + 12.0, 9.0, 2.0);
        }
        if !offer.cost_b.is_empty() {
            draw.item(&offer.cost_b, x + COST_B, y);
        }
        let arrow = if offer.out_of_stock() {
            &sprites.arrow_out_of_stock
        } else {
            &sprites.arrow
        };
        draw.sprite(arrow, x + COST_B + 20.0, y + 3.0, 10.0, 9.0);
        draw.item(&offer.result, x + RESULT, y);
    }

    /// `TradeOfferButton.extractTooltip`: the item under the mouse, or for the keys
    /// the whole trade in words.
    fn offer_tooltip(&self, draw: &mut MenuDraw, index: usize, offer: &Offer) {
        let button = self.button(index);
        if draw.ui.keys_lead {
            let text = in_words(draw.ui.lang, offer);
            draw.focus_tooltip(&text, button);
            return;
        }
        let x = draw.frame.local().0 - button.x;
        if x < 20.0 {
            draw.item_tooltip(&offer.cost_a());
        } else if x > 30.0 && x < 50.0 && !offer.cost_b.is_empty() {
            draw.item_tooltip(&offer.cost_b);
        } else if x > 65.0 {
            draw.item_tooltip(&offer.result);
        }
    }
}

/// `TradeOfferButton.createNarrationMessage`.
fn in_words(lang: &Lang, offer: &Offer) -> String {
    let counted = |stack: &ItemStack| {
        let lines: Vec<_> = item_slot::tooltip_lines(lang, stack)
            .iter()
            .map(crate::text::StyledText::to_plain)
            .collect();
        let count = stack.item_count.to_string();
        lang.format("narration.count_and_item", &[&count, &lines.join(" ")])
    };
    let (cost, result) = (counted(&offer.cost_a()), counted(&offer.result));
    let trade = if offer.cost_b.is_empty() {
        lang.format("narration.trade_offer.one_cost", &[&cost, &result])
    } else {
        let second = counted(&offer.cost_b);
        lang.format(
            "narration.trade_offer.two_costs",
            &[&cost, &second, &result],
        )
    };
    if offer.out_of_stock() {
        lang.format("narration.trade_offer.out_of_stock", &[&trade])
    } else {
        trade
    }
}

impl MenuScreen for MerchantScreen {
    fn background(&mut self, draw: &mut MenuDraw) {
        let menu = draw.menu;
        let list = offers(menu);
        // `tradesChanged`.
        if self.selected >= list.len() {
            self.selected = 0;
        }
        let content = height(list.len());
        self.scroll.refresh(content);
        let sprites = draw.sprites.merchant;
        if list.get(self.selected).is_some_and(Offer::out_of_stock) {
            draw.sprite(&sprites.out_of_stock, 83.0 + 99.0, 35.0, 28.0, 21.0);
        }
        let hovered = self.hovered(draw.frame, list.len());
        draw.clip(AREA);
        for (index, offer) in list.iter().enumerate() {
            let button = self.button(index);
            if button.bottom() < AREA.y || button.y > AREA.bottom() {
                continue;
            }
            let sprite = if hovered == Some(index) {
                &sprites.button_highlighted
            } else {
                &sprites.button
            };
            draw.sprite(sprite, button.x, button.y, button.w, button.h);
            Self::draw_offer(draw, offer, (button.x, button.y));
        }
        draw.unclip();
        let thumb = if self.scroll.scrollable(content) {
            &sprites.scroller
        } else {
            &sprites.scroller_disabled
        };
        let top = AREA.y + self.scroll.thumb_top(content);
        draw.sprite(thumb, AREA.right() - BAR_WIDTH, top, BAR_WIDTH, THUMB);
        if let Some(trades) = menu.trades.as_ref()
            && trades.show_progress
            && !list.is_empty()
        {
            progress_bar(draw, trades.level, trades.xp);
        }
    }

    fn foreground(&mut self, draw: &mut MenuDraw) {
        let menu = draw.menu;
        let lang = draw.ui.lang;
        let trades = menu.trades.as_ref();
        let title_x = |width: f32| (49.0 + 276.0 / 2.0 - width / 2.0).floor();
        if let Some(t) = trades
            && (1..=5).contains(&t.level)
            && t.show_progress
        {
            let key = format!("merchant.level.{}", t.level);
            let level = lang.get_dynamic(&key);
            let title = lang.format("merchant.title", &[&menu.title.to_plain(), level]);
            let x = title_x(draw.text_width(&title));
            draw.text(&title, x, 6.0, LABEL);
        } else {
            let x = title_x(draw.styled_width(&menu.title));
            draw.styled(&menu.title, x, 6.0, LABEL);
        }
        let label = lang.get("merchant.trades");
        let width = draw.text_width(label);
        draw.text(label, (5.0 - width / 2.0 + 48.0).floor(), 6.0, LABEL);

        let list = offers(menu);
        if list.get(self.selected).is_some_and(Offer::out_of_stock)
            && draw.frame.hovers(186.0, 35.0, 22.0, 21.0)
            && trades.is_some_and(|t| t.can_restock)
        {
            draw.tooltip(&[lang.get("merchant.deprecated").to_owned()]);
        }
        if let Some(index) = self.hovered(draw.frame, list.len()) {
            self.offer_tooltip(draw, index, &list[index]);
        }
    }

    fn press(
        &mut self,
        frame: Frame,
        button: MouseButtonKind,
        ctx: &mut OverlayContext,
    ) -> Option<OverlayAction> {
        let count = offers(ctx.container.as_deref()?).len();
        let repeat = ctx.config.input.binds.get(Action::RepeatRecipeOrTrade);
        self.click(frame, button, repeat, count)
    }

    fn drag(&mut self, frame: Frame, ctx: &mut OverlayContext) {
        if let Some(menu) = ctx.container.as_deref() {
            let content = height(offers(menu).len());
            self.scroll
                .drag(frame.cursor.1, frame.top + AREA.y, content);
        }
    }

    fn release(&mut self) {
        self.scroll.release();
    }

    fn wheel(&mut self, frame: Frame, lines: f32, ctx: &mut OverlayContext) -> bool {
        let Some(menu) = ctx.container.as_deref().filter(|_| in_area(frame)) else {
            return false;
        };
        self.scroll
            .wheel(lines * BUTTON.1, height(offers(menu).len()));
        true
    }

    /// The repeat key.
    fn key(
        &mut self,
        bind: Option<&InputBind>,
        _text: &[TextEvent],
        ctx: &mut OverlayContext,
    ) -> Option<Vec<OverlayAction>> {
        let repeat = ctx.config.input.binds.get(Action::RepeatRecipeOrTrade);
        if bind != Some(repeat) {
            return None;
        }
        Some(vec![self.repeat()?])
    }

    /// The trades, `BEFORE_INPUT_TAB_GROUP`: all of them, those out of view off, so that
    /// one keeps its place in the list as it scrolls.
    fn nav_nodes(&self, menu: &OpenContainer) -> Vec<Node<()>> {
        (0..offers(menu).len())
            .map(|index| {
                let button = self.button(index);
                let middle = button.y + button.h / 2.0;
                let rect = (button.x, button.y, button.w, button.h);
                Node {
                    enabled: middle >= AREA.y && middle < AREA.bottom(),
                    ..nav_button(rect, Role::BeforeInput, 0)
                }
            })
            .collect()
    }

    /// The next trade that way comes into view, for the arrow to go to it.
    fn nav_scroll(&mut self, index: usize, dir: Direction, menu: &OpenContainer) -> bool {
        let count = offers(menu).len();
        let next = match dir {
            Direction::Up => index.checked_sub(1),
            Direction::Down => Some(index + 1).filter(|&next| next < count),
            Direction::Left | Direction::Right => None,
        };
        if let Some(next) = next {
            let rows = (height(next), height(next + 1));
            self.scroll.reveal(rows, BUTTON.1, height(count));
        }
        false
    }
}

/// `extractProgressBar`.
fn progress_bar(draw: &mut MenuDraw, level: i32, xp: i32) {
    if level >= 5 {
        return;
    }
    let sprites = draw.sprites.merchant;
    draw.sprite(&sprites.xp_background, 136.0, 16.0, 102.0, 5.0);
    let min = merchant::min_xp(level);
    if xp < min || !merchant::can_level_up(level) {
        return;
    }
    let multiplier = 102.0 / (merchant::max_xp(level) - min).nearest_as::<f32>();
    let width = ((multiplier * (xp - min).nearest_as::<f32>())
        .floor()
        .saturating_as::<i32>())
    .min(102);
    draw.sprite_part(
        &sprites.xp_current,
        [102.0, 5.0],
        [0.0, 0.0],
        (136.0, 16.0),
        (width.nearest_as::<f32>(), 5.0),
    );
    let future = draw.menu.future_trader_xp();
    if future > 0 {
        let future_width = ((future.nearest_as::<f32>() * multiplier)
            .floor()
            .saturating_as::<i32>())
        .min(102 - width);
        draw.sprite_part(
            &sprites.xp_result,
            [102.0, 5.0],
            [width.nearest_as::<f32>(), 0.0],
            (136.0 + width.nearest_as::<f32>(), 16.0),
            (future_width.nearest_as::<f32>(), 5.0),
        );
    }
}
#[cfg(test)]
mod tests;
