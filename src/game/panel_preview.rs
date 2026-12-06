//! The entity a mod's panel shows by type (`gui/panel` `entity` op): a
//! fresh entity in its default state, turned toward the mouse like the
//! inventory's player and drawn into a GPU picture. One per frame.

use std::collections::HashMap;

use melon_base::gfx::TextureId;
use melon_gui::entity_preview::EntityPreview;
use melon_render::{PictureDraw, pixel_projection};
use melon_world::entity::tracker::ClientEntity;
use melon_world::entity::wire::AddEntity;
use miraculix::cast::Cast;
use pumpkin_data::entity::EntityType;

use super::entity_preview::{PICTURE_DEPTH, entity_draws, sized_picture};
use super::world_resources::WorldResources;
use super::{InWorld, ModHooks};
use crate::render::ActiveRenderer;

/// How much of the panel's box the entity fills.
const FILL: f32 = 0.8;

#[derive(Default)]
pub(super) struct PanelPreview {
    /// The picture it is drawn into.
    picture: Option<TextureId>,
    /// Entities by type, made once (`None`: not a known type).
    entities: HashMap<String, Option<ClientEntity>>,
    /// This frame's: the type, its box and the picture.
    pub current: Option<(String, [f32; 4], TextureId)>,
}

impl PanelPreview {
    pub(super) fn release(&mut self, renderer: &mut ActiveRenderer) {
        if let Some(texture) = self.picture.take() {
            renderer.free_texture(texture);
        }
    }
}

/// `entity` as a client entity at the origin, as a spawn packet would make it.
fn spawned(entity: &str) -> Option<ClientEntity> {
    let ty = EntityType::from_name(entity)?;
    ClientEntity::spawn(&AddEntity {
        id: -1,
        uuid: uuid::Uuid::nil(),
        kind: i32::from(ty.id),
        pos: [0.0; 3],
        velocity: [0.0; 3],
        pitch: 0.0,
        yaw: 0.0,
        head_yaw: 0.0,
        data: 0,
    })
}

impl InWorld {
    /// Draws the first entity the panels showed last frame, for this one's.
    pub(super) fn prepare_panel_preview(
        &mut self,
        renderer: &mut ActiveRenderer,
        assets: &WorldResources,
        gui_scale: u32,
    ) {
        self.preview.panel.current = None;
        if self.preview.cpu_only || !self.mods_shown() {
            return;
        }
        let Some(request) = self.mods.entities().first().cloned() else {
            return;
        };
        let panel = &mut self.preview.panel;
        let Some(entity) = panel
            .entities
            .entry(request.entity.clone())
            .or_insert_with(|| spawned(&request.entity))
        else {
            return;
        };
        let [left, top, box_width, box_height] = request.rect;
        let (width, height) = entity.size();
        if box_width <= 0.0 || box_height <= 0.0 || height <= 0.0 {
            return;
        }
        let preview = EntityPreview {
            x0: left,
            y0: top,
            x1: left + box_width,
            y1: top + box_height,
            size: (FILL * box_height / height).min(FILL * box_width / width.max(0.1)),
            offset_y: 0.0,
            mouse: self.mods.mouse(),
            entity: None,
        };
        let scale = gui_scale.max(1).nearest_as::<f32>();
        let pixels = preview.pixels(scale);
        let target = match sized_picture(renderer, &mut panel.picture, pixels) {
            Ok(target) => target,
            Err(e) => {
                melon_base::warn!("No picture for a panel's entity: {e:#}");
                self.preview.cpu_only = true;
                return;
            }
        };
        let mut entities = Vec::new();
        let view = entity_draws(assets, entity, &preview, scale, &mut entities);
        let depth = scale * preview.size * PICTURE_DEPTH;
        self.preview.picture_draws.push(PictureDraw {
            target,
            view_proj: pixel_projection(pixels.0, pixels.1, depth) * view,
            entities,
            glint_armor: Some(assets.glint.armor),
            glint_item: Some(assets.glint.item),
        });
        panel.current = Some((request.entity, request.rect, target));
    }
}
