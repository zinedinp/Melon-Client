//! The look panel (`pumpkin-mod/docs/look-panel.md`): the mods' lines for
//! what the player looks at, and the server's `melon:look` answers. Without a
//! mod that adds lines nothing is sent or drawn; the server is asked only once
//! it registered the channel.

use super::InWorld;
use super::controls::WorldContext;
use super::world_resources::WorldResources;
use melon_base::gfx::quad::DrawList;
use melon_gui::hud::item_slot::ItemPainter;
use melon_gui::hud::look::LookView;
use melon_protocol::component::Component;
use melon_world::item_model::StackKey;
use melon_world::look::element::Line;
use melon_world::look::panel::Panel;
use melon_world::look::server::{self, Target};
use melon_world::look::{self, Looked};
use melon_world::pick::Hit;

/// The panel's state between ticks.
#[derive(Default)]
pub(super) struct LookPanel {
    session: server::Session,
    lines: Vec<Line>,
    view: LookView,
    panel: Panel,
}

impl InWorld {
    /// `melon:look` from the server: its hello or an answer.
    pub(super) fn accept_look_answer(&mut self, body: &[u8]) {
        if let Some(message) = server::parse_message(body) {
            self.look.session.accept(message);
        }
    }

    /// Once a tick: asks the server, then gathers the lines.
    pub(super) fn tick_look(&mut self, ui: &WorldContext) {
        let Some(look) = look::current() else {
            if !self.look.view.is_empty() {
                self.look = LookPanel::default();
            }
            return;
        };
        let panel = look.panel();
        // Mods without `server.remote` count only on the player's own server.
        let remote = !self.joined.is_integrated();
        let target = self.look_target();
        let ask = panel.visible
            && panel.server
            && look.active(remote)
            && self.server_channels.iter().any(|c| c == server::CHANNEL);
        if let Some(body) = self.look.session.tick(target, ask) {
            self.joined
                .session
                .send_custom_payload(server::CHANNEL, &body);
        }
        let lines = match (panel.visible, self.looked()) {
            (true, Some(looked)) => look.lines_for(looked, remote, self.look.session.lines()),
            _ => Vec::new(),
        };
        if lines != self.look.lines {
            self.look.view = LookView::new(&lines, ui.lang, ui.font);
            self.look.lines = lines;
        }
        self.look.panel = panel;
    }

    /// The target as the server knows it.
    fn look_target(&self) -> Option<Target> {
        match self.hit_result? {
            Hit::Block(hit) => Some(Target::Block(hit.pos)),
            Hit::Entity(hit) => Some(Target::Entity(hit.id)),
        }
    }

    /// The target as the rules see it.
    fn looked(&self) -> Option<Looked<'_>> {
        match self.hit_result? {
            Hit::Block(hit) => {
                let [x, y, z] = hit.pos;
                let state = self
                    .level
                    .block_state(x, y, z)
                    .filter(|&state| state != 0)?;
                Some(Looked::Block {
                    state,
                    held: self.inventory.selected_stack().stack(),
                })
            }
            Hit::Entity(hit) => {
                let entity = self.entities.get(hit.id)?;
                let name = (entity.kind == melon_world::entity::kind::EntityKind::Player)
                    .then(|| {
                        self.players
                            .get(&entity.uuid)
                            .map(|player| Component::text(player.name.clone()))
                    })
                    .flatten();
                Some(Looked::Entity { entity, name })
            }
        }
    }

    /// The panel, under the boss bars when at the top centre; hidden while a
    /// screen is open.
    pub(super) fn draw_look(
        &self,
        draw_list: &mut DrawList,
        assets: &WorldResources,
        painter: ItemPainter,
        size: (f32, f32),
    ) {
        if self.overlay.is_some() || self.look.view.is_empty() {
            return;
        }
        let top = self.hud.bosses.bottom(size.1);
        self.look.view.draw(
            draw_list,
            painter,
            assets.hud.look_sprites(),
            &self.look.panel,
            (size, top),
        );
    }

    /// The panel's items, for baking their icons.
    pub(super) fn visit_look_stacks(&self, visit: &mut dyn FnMut(&dyn StackKey) -> bool) -> bool {
        self.look.view.visit_stacks(visit)
    }
}
