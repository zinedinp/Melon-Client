//! The chat input as an [`Overlay`] over the world.

use super::{ChatInput, Completer, Place};
use crate::overlay::chat::abilities::ChatAbilities;
use crate::overlay::container_input::MouseButtonKind;
use crate::overlay::{
    CLICK, ChatExit, Overlay, OverlayAction, OverlayContext, OverlayDraw, OverlayKind,
};
use crate::screen::{CursorKind, TextEvent};
use melon_assets::i18n::Lang;
use melon_net::play::chat::Suggestions;
use melon_settings::input::InputBind;
use melon_settings::options::ChatToggle;

impl Overlay for ChatInput {
    fn kind(&self) -> OverlayKind {
        OverlayKind::Chat
    }

    fn mouse_moved(&mut self, x: f32, y: f32, dragging: bool, ctx: &mut OverlayContext) {
        self.on_mouse_move(x, y);
        self.selecting &= dragging;
        if self.selecting {
            let text_x = self.line.text_x(Self::field(ctx.size));
            self.line.input.drag(x - text_x);
        }
        self.cursor = self.cursor_at(ctx);
    }

    /// The input always has the keys, Tab included.
    fn typing(&self) -> bool {
        true
    }

    fn cursor(&self) -> CursorKind {
        self.cursor
    }

    fn mouse_button(
        &mut self,
        button: MouseButtonKind,
        pressed: bool,
        ctx: &mut OverlayContext,
    ) -> OverlayAction {
        if !pressed || button != MouseButtonKind::Left {
            return OverlayAction::None;
        }
        if self.over_leave_bed(ctx.size)
            && !self.line.over_suggestions(ctx.font, Self::field(ctx.size))
        {
            return OverlayAction::LeaveBed.with_sound(CLICK);
        }
        let known = Completer::known(ctx);
        let completer = Completer::new(ctx, &known);
        self.on_click(
            ctx.chat,
            ctx.font,
            ctx.size,
            ctx.shift,
            ctx.chat_settings,
            &completer,
        )
    }

    fn scroll(&mut self, lines: f32, ctx: &mut OverlayContext) {
        self.on_scroll(lines, ctx.shift, ctx.chat, ctx.font, ctx.size);
    }

    /// `ChatScreen.init`: the display mode from the chat abilities, and
    /// `updateCommandInfo`.
    fn opened(&mut self, ctx: &mut OverlayContext) {
        let abilities = ChatAbilities::current(ctx.chat_settings.visibility);
        ctx.chat.set_prompt(abilities.prompt(), ctx.font, ctx.lang);
        self.line.abilities = abilities;
        let known = Completer::known(ctx);
        let completer = Completer::new(ctx, &known);
        self.line.update_command_info(&completer, false);
        self.line.open_usage(ctx.chat_settings, &completer);
    }

    fn key(
        &mut self,
        _bind: Option<&InputBind>,
        text: &[TextEvent],
        ctx: &mut OverlayContext,
    ) -> Vec<OverlayAction> {
        let known = Completer::known(ctx);
        let mut actions = Vec::new();
        for event in text {
            let completer = Completer::new(ctx, &known);
            let action = self.on_text(event, ctx.chat, ctx.chat_settings, &completer);
            let sent = matches!(action, OverlayAction::Send { .. });
            if !matches!(action, OverlayAction::None) {
                actions.push(action);
            }
            if sent {
                break;
            }
        }
        actions
    }

    fn escape(&mut self) -> OverlayAction {
        if self.line.close_suggestions() {
            return OverlayAction::None;
        }
        match self.place {
            Place::World => OverlayAction::Close(ChatExit::Intentional),
            Place::Bed => OverlayAction::LeaveBed,
        }
    }

    /// `InBedChatScreen.onPlayerWokeUp`: typed text goes on in the usual chat.
    fn tick(&mut self, ctx: &mut OverlayContext) -> Vec<OverlayAction> {
        if self.place == Place::World || ctx.asleep {
            return Vec::new();
        }
        self.place = Place::World;
        if self.is_draft || self.value().is_empty() {
            vec![OverlayAction::Close(ChatExit::Interrupted)]
        } else {
            Vec::new()
        }
    }

    /// `ChatScreen.removed`.
    fn closed(&mut self, exit: ChatExit, ctx: &mut OverlayContext) {
        ctx.chat.reset_scroll();
        ctx.chat.set_prompt(None, ctx.font, ctx.lang);
        let keep = match exit {
            ChatExit::Interrupted => true,
            ChatExit::Intentional => ctx.chat_settings.toggles.on(ChatToggle::SaveDrafts),
            ChatExit::Done => false,
        };
        ctx.chat.draft = if keep { self.draft() } else { None };
    }

    fn receive_suggestions(&mut self, suggestions: Suggestions, lang: &Lang) {
        self.line.receive_suggestions(suggestions, lang);
    }

    fn draw(&mut self, ui: &mut OverlayDraw) {
        self.draw_screen(
            ui.draw_list,
            (ui.painter, ui.textures),
            ui.chat,
            ui.chat_settings,
            ui.lang,
            ui.size,
        );
    }
}
