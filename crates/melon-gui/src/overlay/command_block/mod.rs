//! Vanilla `AbstractCommandBlockEditScreen`: `CommandBlockEditScreen` and
//! `MinecartCommandBlockEditScreen`. An overlay, not a screen, because its line
//! completes commands as the chat's does ([`CommandLine`]).

mod draw;
mod layout;
#[cfg(test)]
mod tests;

use crate::nav::{GroupHint, Node, Role};
use crate::overlay::command_line::{CommandLine, Completer, Form};
use crate::overlay::container_input::MouseButtonKind;
use crate::overlay::{
    CLICK, ChatExit, Overlay, OverlayAction, OverlayContext, OverlayDraw, OverlayKind, OverlayNode,
};
use crate::screen::{CursorKind, TextEvent};
use crate::text::StyledText;
use crate::widgets::Rect;
use crate::widgets::cycle::step;
use crate::widgets::text_input::{Edit, TextInput};
use layout::{Layout, Part};
use melon_assets::i18n::Lang;
use melon_net::play::chat::Suggestions;
use melon_settings::input::InputBind;
use melon_settings::options::ChatSettings;
use melon_world::command_block::{CommandBlock, Mode, Options};
use melon_world::inventory::{Inventory, OpenContainer};

/// `previousEdit.setMaxLength(32500)`.
const MAX_OUTPUT: usize = 32500;
/// What `previousEdit` shows while the output isn't tracked.
const NOT_TRACKED: &str = "-";

/// What carries the command being edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandHolder {
    /// `CommandBlockEntity`, with what its three buttons say.
    Block { pos: [i32; 3], options: Options },
    /// `MinecartCommandBlock`, by entity id.
    Minecart { entity: i32 },
}

/// What Done tells the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandEdit {
    pub holder: CommandHolder,
    pub command: String,
    pub track_output: bool,
}

/// Which of the two text fields has the keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Command,
    Previous,
}

/// How far the screen is with what the server says the block holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Content {
    /// Not said yet: the buttons are off (`enableControls(false)`).
    Awaited,
    /// Filled in; the line's completions are asked for on the next tick.
    Fresh,
    Shown,
}

pub struct CommandBlockOverlay {
    holder: CommandHolder,
    line: CommandLine,
    previous: TextInput,
    /// `BaseCommandBlock.getLastOutput` as text.
    last_output: String,
    track_output: bool,
    content: Content,
    focus: Field,
    /// The left button went down in the focused field and is still held.
    selecting: bool,
    cursor: CursorKind,
    size: (f32, f32),
}

impl CommandBlockOverlay {
    /// `CommandBlockEditScreen` for the block at `pos`: empty and without its
    /// buttons until the server says what it holds ([`Overlay::receive_command_block`]).
    #[must_use]
    pub fn block(pos: [i32; 3], options: Options, size: (f32, f32)) -> Self {
        Self::new(CommandHolder::Block { pos, options }, size)
    }

    /// `MinecartCommandBlockEditScreen` for the minecart `entity`, which holds `block`.
    #[must_use]
    pub fn minecart(entity: i32, block: &CommandBlock, size: (f32, f32), lang: &Lang) -> Self {
        let mut this = Self::new(CommandHolder::Minecart { entity }, size);
        this.fill(block, lang);
        this
    }

    fn new(holder: CommandHolder, size: (f32, f32)) -> Self {
        Self {
            holder,
            line: CommandLine::new(Form::CommandBlock, ""),
            previous: TextInput::new(MAX_OUTPUT),
            last_output: String::new(),
            track_output: true,
            content: Content::Awaited,
            focus: Field::Command,
            selecting: false,
            cursor: CursorKind::Default,
            size,
        }
    }

    /// `updateGui`: shows what the server says `block` holds.
    fn fill(&mut self, block: &CommandBlock, lang: &Lang) {
        self.line.input.set_value(&block.command);
        self.last_output = block
            .last_output
            .as_ref()
            .map_or_default(|output| StyledText::from_component(output, lang).to_plain());
        self.set_track_output(block.track_output);
        self.content = Content::Fresh;
    }

    /// `updatePreviousOutput`.
    fn set_track_output(&mut self, track: bool) {
        self.track_output = track;
        let shown = if track {
            &self.last_output
        } else {
            NOT_TRACKED
        };
        self.previous.set_value(shown);
    }

    fn layout(&self) -> Layout {
        Layout::new(self.size, self.holder)
    }

    /// `Button.active`.
    fn is_active(&self, part: Part) -> bool {
        match part {
            Part::Cancel => true,
            Part::Track | Part::Mode | Part::Conditional | Part::Trigger | Part::Done => {
                self.content != Content::Awaited
            }
        }
    }

    /// The button under the mouse that a click would press.
    fn button_at(&self, (x, y): (f32, f32)) -> Option<Part> {
        self.layout()
            .buttons()
            .find(|(part, rect)| rect.contains(x, y) && self.is_active(*part))
            .map(|(part, _)| part)
    }

    /// The text field at the point; the last output's isn't there while it is empty.
    fn field_at(&self, (x, y): (f32, f32)) -> Option<Field> {
        let layout = self.layout();
        if layout.command().contains(x, y) {
            Some(Field::Command)
        } else if layout.previous().contains(x, y) && !self.previous.is_empty() {
            Some(Field::Previous)
        } else {
            None
        }
    }

    /// The focused field's text, `x` from where it starts on screen.
    fn focused_input(&mut self, x: f32) -> (&mut TextInput, f32) {
        let layout = self.layout();
        match self.focus {
            Field::Command => {
                let text_x = self.line.text_x(layout.command());
                (&mut self.line.input, x - text_x)
            }
            Field::Previous => (&mut self.previous, x - layout.previous_text().0),
        }
    }

    /// `CycleButton.cycleValue`: `delta` places on; `false` when `part` has no values.
    fn cycle(&mut self, part: Part, delta: isize) -> bool {
        let flip = |on: bool| step(&[true, false], on, delta);
        match (part, &mut self.holder) {
            (Part::Track, _) => {
                let track = flip(self.track_output);
                self.set_track_output(track);
            }
            (Part::Mode, CommandHolder::Block { options, .. }) => {
                options.mode = step(&Mode::ALL, options.mode, delta);
            }
            (Part::Conditional, CommandHolder::Block { options, .. }) => {
                options.conditional = flip(options.conditional);
            }
            (Part::Trigger, CommandHolder::Block { options, .. }) => {
                options.automatic = flip(options.automatic);
            }
            (Part::Mode | Part::Conditional | Part::Trigger, CommandHolder::Minecart { .. })
            | (Part::Done | Part::Cancel, _) => return false,
        }
        true
    }

    fn press(&mut self, part: Part, shift: bool) -> OverlayAction {
        let action = match part {
            Part::Done => self.done(),
            Part::Cancel => OverlayAction::Close(ChatExit::Intentional),
            Part::Track | Part::Mode | Part::Conditional | Part::Trigger => {
                self.cycle(part, if shift { -1 } else { 1 });
                OverlayAction::None
            }
        };
        action.with_sound(CLICK)
    }

    /// `onDone`. Vanilla's Enter also sends before the block's data came, and
    /// so empties the block; here nothing goes out until then.
    fn done(&self) -> OverlayAction {
        if self.content == Content::Awaited {
            return OverlayAction::None;
        }
        OverlayAction::Sequence(vec![
            OverlayAction::SetCommand(CommandEdit {
                holder: self.holder,
                command: self.line.value(),
                track_output: self.track_output,
            }),
            OverlayAction::Close(ChatExit::Done),
        ])
    }

    /// One key or typed character.
    fn on_text(
        &mut self,
        event: &TextEvent,
        settings: &ChatSettings,
        completer: &Completer,
    ) -> OverlayAction {
        if self.line.list_key(event, completer) {
            return OverlayAction::None;
        }
        if matches!(event, TextEvent::Enter) {
            return self.done();
        }
        match self.focus {
            // From a controller only: the keyboard's Tab moves the focus then.
            Field::Command if matches!(event, TextEvent::Tab { .. }) => {
                return self.line.complete(settings, completer);
            }
            Field::Command => {
                if self.line.input.handle(event) == Edit::Changed {
                    return self.line.edited(settings, completer);
                }
            }
            Field::Previous => {
                if let Some(event) = read_only(event) {
                    self.previous.handle(event);
                }
            }
        }
        OverlayAction::None
    }
}

/// `event` as a field that can't be edited takes it (`setEditable(false)`):
/// the cursor moves and the text can be copied; `None` when it does nothing.
fn read_only(event: &TextEvent) -> Option<&TextEvent> {
    match event {
        TextEvent::Left { .. }
        | TextEvent::Right { .. }
        | TextEvent::Home { .. }
        | TextEvent::End { .. }
        | TextEvent::SelectAll
        | TextEvent::Copy => Some(event),
        TextEvent::Cut => Some(&TextEvent::Copy),
        TextEvent::Char(_)
        | TextEvent::Preedit(_)
        | TextEvent::Paste(_)
        | TextEvent::Backspace { .. }
        | TextEvent::Delete { .. }
        | TextEvent::Insert
        | TextEvent::Enter
        | TextEvent::Up
        | TextEvent::Down
        | TextEvent::PageUp
        | TextEvent::PageDown
        | TextEvent::Tab { .. } => None,
    }
}

impl Overlay for CommandBlockOverlay {
    fn kind(&self) -> OverlayKind {
        OverlayKind::CommandBlock
    }

    fn command_holder(&self) -> Option<CommandHolder> {
        Some(self.holder)
    }

    /// `Screen.isPauseScreen`, which vanilla leaves on here.
    fn pauses(&self) -> bool {
        true
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.size = (width, height);
    }

    fn receive_command_block(&mut self, block: &CommandBlock, now: Options, lang: &Lang) {
        if let CommandHolder::Block { options, .. } = &mut self.holder {
            *options = now;
            self.fill(block, lang);
        }
    }

    fn receive_suggestions(&mut self, suggestions: Suggestions, lang: &Lang) {
        self.line.receive_suggestions(suggestions, lang);
    }

    fn tick(&mut self, ctx: &mut OverlayContext) -> Vec<OverlayAction> {
        if self.content != Content::Fresh {
            return Vec::new();
        }
        self.content = Content::Shown;
        let known = Completer::known(ctx);
        vec![
            self.line
                .edited(ctx.chat_settings, &Completer::new(ctx, &known)),
        ]
    }

    fn mouse_moved(&mut self, x: f32, y: f32, dragging: bool, ctx: &mut OverlayContext) {
        self.line.mouse = (x, y);
        self.selecting &= dragging;
        if self.selecting {
            let (input, x) = self.focused_input(x);
            input.drag(x);
        }
        let over_list = self
            .line
            .over_suggestions(ctx.font, self.layout().command());
        self.cursor = if over_list || self.button_at((x, y)).is_some() {
            CursorKind::Pointer
        } else if self.field_at((x, y)).is_some() {
            CursorKind::Text
        } else {
            CursorKind::Default
        };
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
        if button != MouseButtonKind::Left {
            return OverlayAction::None;
        }
        if !pressed {
            self.selecting = false;
            return OverlayAction::None;
        }
        let known = Completer::known(ctx);
        let completer = Completer::new(ctx, &known);
        let command = self.layout().command();
        if self.line.click_list(ctx.font, command, &completer) {
            return OverlayAction::None;
        }
        let mouse = self.line.mouse;
        if let Some(field) = self.field_at(mouse) {
            if self.focus != field {
                self.focus = field;
                self.focused_input(0.0).0.restart_blink();
            }
            let (input, x) = self.focused_input(mouse.0);
            input.click(x, ctx.shift);
            self.selecting = true;
            return OverlayAction::None;
        }
        self.button_at(mouse)
            .map_or(OverlayAction::None, |part| self.press(part, ctx.shift))
    }

    /// The list under the mouse, else a button's value: up steps back
    /// (`CycleButton.mouseScrolled`).
    fn scroll(&mut self, lines: f32, ctx: &mut OverlayContext) {
        let field = self.layout().command();
        if self
            .line
            .scroll_list(lines.clamp(-1.0, 1.0), ctx.font, field)
            || lines == 0.0
        {
            return;
        }
        if let Some(part) = self.button_at(self.line.mouse) {
            self.cycle(part, if lines > 0.0 { -1 } else { 1 });
        }
    }

    fn key(
        &mut self,
        _bind: Option<&InputBind>,
        text: &[TextEvent],
        ctx: &mut OverlayContext,
    ) -> Vec<OverlayAction> {
        let known = Completer::known(ctx);
        let completer = Completer::new(ctx, &known);
        text.iter()
            .map(|event| self.on_text(event, ctx.chat_settings, &completer))
            .filter(|action| !matches!(action, OverlayAction::None))
            .collect()
    }

    fn escape(&mut self) -> OverlayAction {
        if self.line.close_suggestions() {
            OverlayAction::None
        } else {
            OverlayAction::Close(ChatExit::Intentional)
        }
    }

    fn typing(&self) -> bool {
        true
    }

    fn takes_tab(&self) -> bool {
        self.line.is_completing()
    }

    fn completes(&self) -> bool {
        true
    }

    /// The command's, while it has the keys: a click on it brings them back.
    fn text_field(&self) -> Option<Rect> {
        (self.focus == Field::Command).then(|| self.layout().command())
    }

    /// The fields, then the buttons, each its own stop for Tab.
    fn nav_nodes(
        &self,
        _inventory: &Inventory,
        _container: Option<&OpenContainer>,
    ) -> Vec<Node<OverlayNode>> {
        let layout = self.layout();
        let mut nodes = vec![(layout.command(), true)];
        if !self.previous.is_empty() {
            nodes.push((layout.previous(), true));
        }
        nodes.extend(
            layout
                .buttons()
                .map(|(part, rect)| (rect, self.is_active(part))),
        );
        (0_u16..)
            .zip(nodes)
            .map(|(part, (rect, enabled))| Node {
                enabled,
                ..Node::new(
                    OverlayNode::Widget(usize::from(part)),
                    rect,
                    GroupHint::Role {
                        role: Role::BeforeInput,
                        part,
                    },
                )
            })
            .collect()
    }

    fn draw(&mut self, ui: &mut OverlayDraw) {
        self.draw_screen(ui);
    }
}
