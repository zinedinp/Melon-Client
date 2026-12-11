//! The look panel (`pumpkin-mod/docs/look-panel.md`): the mods' lines for
//! what the player looks at, and the server's `melon:look` answers. Without a
//! mod that adds lines nothing is sent or drawn; the server is asked only once
//! it registered the channel. A fluid is looked at only while a rule is
//! about fluids; otherwise the panel looks through it, as the outline does.

use super::InWorld;
use super::controls::WorldContext;
use super::keys::KeyFlag;
use super::world_resources::WorldResources;
use melon_base::gfx::quad::DrawList;
use melon_gui::hud::item_slot::ItemPainter;
use melon_gui::hud::look::LookView;
use melon_protocol::component::Component;
use melon_world::item_model::StackKey;
use melon_world::look::element::Line;
use melon_world::look::panel::Panel;
use melon_world::look::server::{self, Target};
use melon_world::look::sources::Viewer;
use melon_world::look::{self, Looked};
use melon_world::pick::{self, Hit};

/// The panel's state between ticks.
#[derive(Default)]
pub(super) struct LookPanel {
    session: server::Session,
    lines: Vec<Line>,
    view: LookView,
    panel: Panel,
    /// Hidden with the toggle key, until it is pressed again.
    hidden: bool,
    /// The fluid looked at in front of the hit, by position and block state.
    fluid: Option<([i32; 3], u16)>,
}

impl InWorld {
    /// The toggle key: hides or shows the panel.
    pub(super) fn toggle_look(&mut self) {
        self.look.hidden = !self.look.hidden;
    }

    /// Loads the sprites the panel's `icon` elements name.
    pub(crate) fn prepare_look(
        &self,
        renderer: &mut dyn melon_render::Resources,
        assets: &melon_assets::assets::Assets,
        resources: &mut WorldResources,
    ) {
        resources
            .look_icons
            .prepare(renderer, assets, self.look.view.icon_ids());
    }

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
        let mut panel = look.panel();
        panel.visible &= !self.look.hidden;
        // Mods without `server.remote` count only on the player's own server.
        let remote = !self.joined.is_integrated();
        self.look.fluid = (panel.visible && look.wants_fluids(remote))
            .then(|| self.looked_fluid())
            .flatten();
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
        let sneaking = self.keys.flags.on(KeyFlag::Sneak);
        let viewer = Viewer {
            sneaking,
            details: self.keys.flags.on(KeyFlag::LookDetails) || (panel.details_sneak && sneaking),
        };
        let lines = match (panel.visible, self.looked()) {
            (true, Some(looked)) => {
                look.lines_for(looked, viewer, remote, self.look.session.lines())
            }
            _ => Vec::new(),
        };
        if lines != self.look.lines {
            self.look.view = LookView::new(&lines, ui.lang, ui.font);
            self.look.lines = lines;
        }
        self.look.panel = panel;
    }

    /// A fluid in front of the hit within block reach, `ClipContext.Fluid.ANY`
    /// as Jade picks; not one in the block that is hit (waterlogged), nor
    /// the one the eye is in.
    fn looked_fluid(&self) -> Option<([i32; 3], u16)> {
        let eye = self.player.tick_eye();
        let range = if self.game_mode.current.has_infinite_materials() {
            pick::CREATIVE_RANGE
        } else {
            pick::SURVIVAL_RANGE
        };
        let end = eye + self.player.forward_vector().as_dvec3() * range;
        let hit = pick::clip_blocks_and_fluids(&self.level, eye, end).filter(|hit| !hit.inside)?;
        let [x, y, z] = hit.pos;
        let state = self.level.block_state(x, y, z)?;
        melon_world::fluid::fluid_of(state)?;
        let distance = hit.location.distance_squared(eye);
        let in_front = match self.hit_result {
            None => true,
            Some(Hit::Block(block)) => {
                block.pos != hit.pos && distance < block.location.distance_squared(eye)
            }
            Some(Hit::Entity(entity)) => distance < entity.location.distance_squared(eye),
        };
        in_front.then_some((hit.pos, state))
    }

    /// The target as the server knows it.
    fn look_target(&self) -> Option<Target> {
        if let Some((pos, _)) = self.look.fluid {
            return Some(Target::Block(pos));
        }
        match self.hit_result? {
            Hit::Block(hit) => Some(Target::Block(hit.pos)),
            Hit::Entity(hit) => Some(Target::Entity(hit.id)),
        }
    }

    /// The target as the rules see it.
    fn looked(&self) -> Option<Looked<'_>> {
        if let Some((_, state)) = self.look.fluid {
            return Some(Looked::Fluid { state });
        }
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
                    progress: self.break_progress(hit.pos),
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
                // A tamed animal's owner, named while in the player list.
                let owner = entity
                    .tame_owner()
                    .and_then(|owner| self.players.get(&owner))
                    .map(|player| player.name.as_str());
                Some(Looked::Entity {
                    entity,
                    name,
                    owner,
                })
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
            assets.hud.look_sprites(&assets.look_icons),
            &self.look.panel,
            (size, top),
        );
    }

    /// The panel's items, for baking their icons.
    pub(super) fn visit_look_stacks(&self, visit: &mut dyn FnMut(&dyn StackKey) -> bool) -> bool {
        self.look.view.visit_stacks(visit)
    }
}
