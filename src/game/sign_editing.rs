//! Writing on a sign (`LocalPlayer.openTextEdit`): its text in the world
//! follows what is typed, and the server hears of it when the screen closes.

use glam::{DVec3, IVec3};

use super::InWorld;
use super::world_resources::WorldResources;
use crate::render::ActiveRenderer;
use melon_assets::i18n::Lang;
use melon_gui::screens::ingame::sign_edit::{SignEditScreen, SignToEdit};
use melon_gui::text::StyledText;
use melon_protocol::component::{Component, Contents};
use melon_world::sign::{LINES, SignBlock, SignSide};

/// How far past the block reach a sign can still be written on
/// (`SignBlockEntity.playerIsTooFarAwayToEdit`).
const REACH_BUFFER: f64 = 4.0;

/// The sign being written on.
pub(super) struct SignEdit {
    pos: [i32; 3],
    side: SignSide,
    lines: [String; LINES],
    /// Its screen is open; until then the app has to open it.
    opened: bool,
}

/// `Component.getString`: literal text keeps its `§` codes.
fn line_text(line: &Component, lang: &Lang) -> String {
    match &*line.contents {
        Contents::Text(text) if line.extra.is_empty() => text.clone(),
        _ => StyledText::from_component(line, lang).to_plain(),
    }
}

impl InWorld {
    /// `ClientPacketListener.handleOpenSignEditor`.
    pub(super) fn open_sign_editor(&mut self, pos: [i32; 3], side: SignSide, lang: &Lang) {
        if self.sign_block(pos).is_none() {
            melon_base::warn!("No sign to edit at {pos:?}");
            return;
        }
        self.finish_sign();
        let sign = self.level.sign(pos).cloned().unwrap_or_default();
        let lines = sign.text(side).messages.each_ref();
        self.sign_edit = Some(SignEdit {
            pos,
            side,
            lines: lines.map(|line| line_text(line, lang)),
            opened: false,
        });
    }

    fn sign_block(&self, [x, y, z]: [i32; 3]) -> Option<SignBlock> {
        SignBlock::of(self.level.block_state(x, y, z)?)
    }

    /// The screen to open for the sign the server asked to edit, once.
    pub fn sign_screen(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &mut WorldResources,
    ) -> Option<SignEditScreen> {
        let edit = self.sign_edit.as_mut().filter(|edit| !edit.opened)?;
        edit.opened = true;
        let (pos, side, lines) = (edit.pos, edit.side, edit.lines.clone());
        let block = self.sign_block(pos)?;
        let folder = if block.hanging {
            "hanging_signs"
        } else {
            "signs"
        };
        let board = format!("minecraft:gui/{folder}/{}", block.wood);
        assets.mobs.prepare_texture(renderer, &board);
        let sign = self.level.sign(pos).cloned().unwrap_or_default();
        Some(SignEditScreen::new(&SignToEdit {
            block,
            lines,
            text_color: sign.text(side).text_color(),
            board: assets.mobs.texture(&board),
        }))
    }

    /// Whether a sign is being written on.
    #[must_use]
    pub fn editing_sign(&self) -> bool {
        self.sign_edit.is_some()
    }

    /// `AbstractSignEditScreen.isValid`: the sign is there and in reach.
    #[must_use]
    pub fn can_edit_sign(&self) -> bool {
        let Some(edit) = &self.sign_edit else {
            return false;
        };
        let corner = IVec3::from(edit.pos).as_dvec3();
        let eye = self.player.tick_eye();
        let nearest = eye.clamp(corner, corner + DVec3::ONE);
        let reach = self.block_interaction_range() + REACH_BUFFER;
        self.sign_block(edit.pos).is_some() && nearest.distance_squared(eye) < reach * reach
    }

    /// `AbstractSignEditScreen.setMessage`.
    pub fn write_sign(&mut self, lines: [String; LINES]) {
        let Some(edit) = &mut self.sign_edit else {
            return;
        };
        edit.lines = lines;
        let mut sign = self.level.sign(edit.pos).cloned().unwrap_or_default();
        let text = sign.text(edit.side).with_lines(&edit.lines);
        sign.set_text(edit.side, text);
        self.level.set_sign(edit.pos, sign);
    }

    /// `AbstractSignEditScreen.removed`: tells the server what was written.
    pub fn finish_sign(&mut self) {
        if let Some(edit) = self.sign_edit.take() {
            let session = &self.joined.session;
            session.send_sign_update(edit.pos, &edit.lines, edit.side);
        }
    }
}
