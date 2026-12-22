//! What signs say (`AbstractSignRenderer.submitSignText`), as meshes; their
//! boards are block models.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{DVec3, IVec3, Mat4};

use super::InWorld;
use super::heads::sees_block_entity;
use super::text_displays::push_quad;
use crate::render::ActiveRenderer;
use melon_assets::i18n::Lang;
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;
use melon_core::math::{ChunkHash, argb};
use melon_gui::hud::item_slot::ItemPainter;
use melon_gui::text::{self, StyledText};
use melon_render::{Blending, EntityDraw, Glint, MeshId, PackId, RenderLayer};
use melon_world::block_entity::VIEW_DISTANCE;
use melon_world::culling::Culler;
use melon_world::lightmap::{self, LightmapParams};
use melon_world::mesh::WorldVertex;
use melon_world::sign::{SignBlock, SignSide, SignText};
use miraculix::cast::Cast;

/// `AbstractSignRenderer.OUTLINE_RENDER_DISTANCE`.
const OUTLINE_DISTANCE: f64 = 16.0;
/// How far the meshes are kept beyond the view distance, which is taken to
/// the camera and not the eyes.
const MARGIN: f32 = 8.0;
/// Glowing text over its outline, in pixels of text (vanilla's polygon offset).
const OUTLINED_DEPTH: f32 = 0.1;

/// One side of one sign. The text is compared by its pointer: the level
/// shares a new one for every change.
struct Kept {
    text: Arc<SignText>,
    state: u16,
    outline: Option<u32>,
    parts: Vec<(TextureId, MeshId)>,
    model: Mat4,
    seen: bool,
}

#[derive(Default)]
pub(super) struct SignMeshes {
    kept: HashMap<([i32; 3], SignSide), Kept, ChunkHash>,
}

impl SignMeshes {
    pub(super) fn clear(&mut self, renderer: &mut ActiveRenderer) {
        for (_, kept) in self.kept.drain() {
            free(renderer, &kept);
        }
    }

    /// The signs with text `culler` lets through.
    pub(super) fn visible(&self, culler: &Culler) -> Vec<[i32; 3]> {
        let mut signs: Vec<_> = self
            .kept
            .keys()
            .map(|&(pos, _)| pos)
            .filter(|&pos| sees_block_entity(culler, pos))
            .collect();
        signs.sort_unstable();
        signs.dedup();
        signs
    }
}

fn free(renderer: &mut ActiveRenderer, kept: &Kept) {
    for &(_, mesh) in &kept.parts {
        renderer.free_mesh(mesh);
    }
}

/// The quads of `text`, per texture, in pixels around its middle.
fn build(
    text: &SignText,
    block: SignBlock,
    outline: Option<u32>,
    painter: ItemPainter,
    lang: &Lang,
) -> Vec<(TextureId, Vec<WorldVertex>)> {
    let middle = block.line_height() * 2.0;
    let paint = |color: u32| {
        let [red, green, blue, _] = argb(color);
        text::TextPaint {
            shadow: false,
            ..painter.paint([red, green, blue])
        }
    };
    let (mut under, mut over) = (DrawList::new(), DrawList::new());
    for (i, message) in text.messages.iter().enumerate() {
        let line = StyledText::from_component(message, lang);
        // `font.split`: what doesn't fit isn't shown.
        let Some(line) = text::wrap(painter.font, &line, block.max_line_width())
            .into_iter()
            .next()
        else {
            continue;
        };
        let width = text::width(painter.font, &line).ceil();
        let at = (
            -(width / 2.0).trunc(),
            i.nearest_as::<f32>() * block.line_height() - middle,
        );
        if let Some(outline) = outline {
            text::draw_outline(&mut under, &paint(outline), &line, at);
        }
        text::draw(&mut over, &paint(text.text_color()), &line, at.0, at.1);
    }
    let mut parts: Vec<(TextureId, Vec<WorldVertex>)> = Vec::new();
    for (list, depth) in [(&under, 0.0), (&over, OUTLINED_DEPTH)] {
        for call in &list.calls {
            let from = (call.first / 6 * 4) as usize;
            let quads = &list.vertices[from..from + (call.count / 6 * 4) as usize];
            let at = parts
                .iter()
                .position(|(texture, _)| *texture == call.texture)
                .unwrap_or_else(|| {
                    parts.push((call.texture, Vec::new()));
                    parts.len() - 1
                });
            for quad in quads.as_chunks::<4>().0 {
                push_quad(&mut parts[at].1, quad, depth);
            }
        }
    }
    parts
}

impl InWorld {
    /// Builds the meshes of the signs near the player whose text changed.
    pub fn prepare_signs(
        &mut self,
        renderer: &mut ActiveRenderer,
        painter: ItemPainter,
        lang: &Lang,
    ) {
        let eye = self.player.tick_eye();
        let reach = f64::from(VIEW_DISTANCE + MARGIN);
        let scoping = self.scoping_eye().is_some();
        let meshes = &mut self.entity_meshes.signs;
        for kept in meshes.kept.values_mut() {
            kept.seen = false;
        }
        for (pos, sign) in self.level.signs() {
            let center = IVec3::from(pos).as_dvec3() + DVec3::splat(0.5);
            let distance = center.distance_squared(eye);
            if distance > reach * reach {
                continue;
            }
            let near = scoping || distance < OUTLINE_DISTANCE * OUTLINE_DISTANCE;
            for side in [SignSide::Front, SignSide::Back] {
                let text = sign.text(side);
                if text.is_empty() {
                    continue;
                }
                let Some(state) = self.level.block_state(pos[0], pos[1], pos[2]) else {
                    continue;
                };
                let outline = text.outline_color(near);
                if let Some(kept) = meshes.kept.get_mut(&(pos, side))
                    && Arc::ptr_eq(&kept.text, text)
                    && (kept.state, kept.outline) == (state, outline)
                {
                    kept.seen = true;
                    continue;
                }
                let Some(block) = SignBlock::of(state) else {
                    continue;
                };
                let mut parts = Vec::new();
                for (texture, vertices) in build(text, block, outline, painter, lang) {
                    match renderer.upload_mesh(&vertices) {
                        Ok(mesh) => parts.push((texture, mesh)),
                        Err(e) => melon_base::warn!("Sign text mesh failed: {e:#}"),
                    }
                }
                let kept = Kept {
                    text: Arc::clone(text),
                    state,
                    outline,
                    parts,
                    model: block.text_transform(side),
                    seen: true,
                };
                if let Some(old) = meshes.kept.insert((pos, side), kept) {
                    free(renderer, &old);
                }
            }
        }
        meshes.kept.retain(|_, kept| {
            if !kept.seen {
                free(renderer, kept);
            }
            kept.seen
        });
    }

    /// The text of the signs in `visible`.
    pub(super) fn sign_draws(
        &self,
        visible: &[[i32; 3]],
        params: &LightmapParams,
        out: &mut Vec<EntityDraw>,
    ) {
        for &pos in visible {
            let origin = IVec3::from(pos);
            let center = origin.as_vec3() + glam::Vec3::splat(0.5);
            let levels = self.levels_at_eye(center, 0);
            for side in [SignSide::Front, SignSide::Back] {
                let Some(kept) = self.entity_meshes.signs.kept.get(&(pos, side)) else {
                    continue;
                };
                // `LightCoordsUtil.FULL_BRIGHT` for what glows.
                let light = if kept.text.glowing { [15, 15] } else { levels };
                for &(texture, mesh) in &kept.parts {
                    out.push(EntityDraw {
                        item: "",
                        pack: PackId::Block {
                            state: kept.state,
                            light,
                        },
                        scroll: None,
                        alpha: 1.0,
                        mesh,
                        atlas: texture,
                        model: kept.model,
                        origin,
                        layer: RenderLayer::Entities,
                        blend: Blending::Text,
                        light: Some(lightmap::sample_lit(light[0], light[1], params)),
                        overlay: 0.0,
                        glint: Glint::None,
                    });
                }
            }
        }
    }
}
