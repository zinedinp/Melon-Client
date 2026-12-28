//! Debug lines in the world (vanilla's `Gizmos`).

use glam::{DVec3, IVec3, Mat4, Vec3};

use crate::render::ActiveRenderer;
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::{DrawList, Vertex};
use melon_gui::text::font::Font;
use melon_render::{Blending, EntityDraw, LineDraw, LineMeshId, LineStyle, MeshId, RenderLayer};
use melon_world::block::direction::Direction;
use melon_world::mesh::{LineSegment, WorldVertex};
use melon_world::physics::Aabb;
use miraculix::cast::Cast;

/// `GizmoStyle.stroke`'s width, in pixels.
pub(super) const DEFAULT_WIDTH: f32 = 2.5;
/// How far ahead of the eye a line is cut off (`GizmoFeatureRenderer.buildLines`).
const NEAR: f64 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Line {
    pub a: DVec3,
    pub b: DVec3,
    /// `ARGB.colorFromFloat`: red, green, blue, alpha.
    pub color: [f32; 4],
    /// Pixels wide, whatever the window's size (`LineGizmo.width`).
    pub width: f32,
}

/// `PointGizmo`: a square `size` pixels wide on screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Point {
    pub at: DVec3,
    pub color: [f32; 4],
    pub size: f32,
}

/// A filled quad (`GizmoStyle.fill`), its corners in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Fill {
    pub corners: [DVec3; 4],
    pub color: [f32; 4],
}

/// `TextGizmo`: text turned to the camera, centred on `at`.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct WorldText {
    pub at: DVec3,
    pub text: String,
    pub color: [f32; 4],
    /// `TextGizmo.Style.scale`: sixteenths of a block per text pixel.
    pub scale: f32,
}

/// `TextGizmo.Style.DEFAULT_SCALE`.
pub(super) const TEXT_SCALE: f32 = 0.32;

/// The lines, faces and text of one frame.
#[derive(Default)]
pub(super) struct Gizmos {
    lines: Vec<Line>,
    points: Vec<Point>,
    fills: Vec<Fill>,
    texts: Vec<WorldText>,
}

impl Gizmos {
    /// Empties it, keeping the room for the next frame's.
    pub(super) fn clear(&mut self) {
        self.lines.clear();
        self.points.clear();
        self.fills.clear();
        self.texts.clear();
    }

    pub(super) fn line(&mut self, a: DVec3, b: DVec3, color: [f32; 4], width: f32) {
        self.lines.push(Line { a, b, color, width });
    }

    /// `Gizmos.cuboid`: the twelve edges.
    pub(super) fn cuboid(&mut self, bounds: &Aabb, color: [f32; 4], width: f32) {
        let (lo, hi) = (bounds.min, bounds.max);
        let corner = |x: bool, y: bool, z: bool| {
            DVec3::new(
                if x { hi.x } else { lo.x },
                if y { hi.y } else { lo.y },
                if z { hi.z } else { lo.z },
            )
        };
        for (y, z) in [(false, false), (true, false), (false, true), (true, true)] {
            self.line(corner(false, y, z), corner(true, y, z), color, width);
        }
        for (x, z) in [(false, false), (true, false), (false, true), (true, true)] {
            self.line(corner(x, false, z), corner(x, true, z), color, width);
        }
        for (x, y) in [(false, false), (true, false), (false, true), (true, true)] {
            self.line(corner(x, y, false), corner(x, y, true), color, width);
        }
    }

    /// `Gizmos.cuboid` with `coloredCornerStroke`: the edges from the lowest corner
    /// are red along x, green along y and blue along z.
    pub(super) fn cornered_cuboid(&mut self, bounds: &Aabb, color: [f32; 4], width: f32) {
        // `ARGB.multiply` by 0xFFFF7777, 0xFF77FF77 and 0xFF7777FF.
        const DIM: f32 = 119.0 / 255.0;
        let first = self.lines.len();
        self.cuboid(bounds, color, width);
        for line in &mut self.lines[first..] {
            if line.a != bounds.min {
                continue;
            }
            let along = line.b - line.a;
            for (channel, length) in along.to_array().into_iter().enumerate() {
                if length == 0.0 {
                    line.color[channel] *= DIM;
                }
            }
        }
    }

    /// `Gizmos.point`: a square `size` pixels wide on screen.
    pub(super) fn point(&mut self, at: DVec3, color: [f32; 4], size: f32) {
        self.points.push(Point { at, color, size });
    }

    /// `ArrowGizmo`: the line and four barbs at 45 degrees back from its
    /// tip, a tenth of its length long (0.1 to 1 block) along it and as far
    /// out.
    pub(super) fn arrow(&mut self, from: DVec3, to: DVec3, color: [f32; 4], width: f32) {
        self.line(from, to, color, width);
        let Some(dir) = (to - from).as_vec3().try_normalize() else {
            return;
        };
        let rotation = glam::Quat::from_rotation_arc(Vec3::X, dir);
        let len = (to.distance(from).nearest_as::<f32>() * 0.1).clamp(0.1, 1.0);
        for tip in [
            Vec3::new(-len, len, 0.0),
            Vec3::new(-len, 0.0, len),
            Vec3::new(-len, -len, 0.0),
            Vec3::new(-len, 0.0, -len),
        ] {
            self.line(to + (rotation * tip).as_dvec3(), to, color, width);
        }
    }

    /// `Gizmos.rect` with a fill: the face of the box `min`..`max` toward
    /// `face`.
    pub(super) fn face(&mut self, min: DVec3, max: DVec3, face: Direction, color: [f32; 4]) {
        let (lo, hi) = (min, max);
        let corners = match face {
            Direction::Down => [
                DVec3::new(lo.x, lo.y, lo.z),
                DVec3::new(hi.x, lo.y, lo.z),
                DVec3::new(hi.x, lo.y, hi.z),
                DVec3::new(lo.x, lo.y, hi.z),
            ],
            Direction::Up => [
                DVec3::new(lo.x, hi.y, lo.z),
                DVec3::new(lo.x, hi.y, hi.z),
                DVec3::new(hi.x, hi.y, hi.z),
                DVec3::new(hi.x, hi.y, lo.z),
            ],
            Direction::North => [
                DVec3::new(lo.x, lo.y, lo.z),
                DVec3::new(lo.x, hi.y, lo.z),
                DVec3::new(hi.x, hi.y, lo.z),
                DVec3::new(hi.x, lo.y, lo.z),
            ],
            Direction::South => [
                DVec3::new(lo.x, lo.y, hi.z),
                DVec3::new(hi.x, lo.y, hi.z),
                DVec3::new(hi.x, hi.y, hi.z),
                DVec3::new(lo.x, hi.y, hi.z),
            ],
            Direction::West => [
                DVec3::new(lo.x, lo.y, lo.z),
                DVec3::new(lo.x, lo.y, hi.z),
                DVec3::new(lo.x, hi.y, hi.z),
                DVec3::new(lo.x, hi.y, lo.z),
            ],
            Direction::East => [
                DVec3::new(hi.x, lo.y, lo.z),
                DVec3::new(hi.x, hi.y, lo.z),
                DVec3::new(hi.x, hi.y, hi.z),
                DVec3::new(hi.x, lo.y, hi.z),
            ],
        };
        self.fills.push(Fill { corners, color });
    }

    /// `Gizmos.cuboid` with a fill: all six faces.
    pub(super) fn filled_cuboid(&mut self, bounds: &Aabb, color: [f32; 4]) {
        for face in Direction::ALL {
            self.face(bounds.min, bounds.max, face, color);
        }
    }

    /// `Gizmos.billboardText`.
    pub(super) fn text(&mut self, at: DVec3, text: impl Into<String>, color: [f32; 4], scale: f32) {
        self.texts.push(WorldText {
            at,
            text: text.into(),
            color,
            scale,
        });
    }

    pub(super) fn extend_fills(&mut self, fills: &[Fill]) {
        self.fills.extend_from_slice(fills);
    }

    pub(super) fn extend_lines(&mut self, lines: &[Line]) {
        self.lines.extend_from_slice(lines);
    }

    pub(super) fn extend_texts(&mut self, texts: &[WorldText]) {
        self.texts.extend_from_slice(texts);
    }

    pub(super) fn take_fills(&mut self) -> Vec<Fill> {
        std::mem::take(&mut self.fills)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.lines.len()
    }
}

/// The meshes of the last frame's gizmos: the lines, the filled faces
/// (blended), and the text, one mesh per font page.
#[derive(Default)]
pub(super) struct GizmoMesh {
    /// The opaque lines and points, then the see-through ones
    /// (`DrawableGizmoPrimitives`' two groups).
    lines: [Slot<LineSegment>; 2],
    fills: Slot<WorldVertex>,
    texts: Vec<(TextureId, Slot<WorldVertex>)>,
}

/// The font and the camera's axes, for [`Gizmos::text`].
#[derive(Clone, Copy)]
pub(super) struct TextView<'a> {
    pub font: &'a Font,
    pub pages: &'a [TextureId],
    /// The camera's right and up, in the world.
    pub right: Vec3,
    pub up: Vec3,
}

/// What a [`Slot`] uploads: vertices or line segments.
trait Upload: Copy + PartialEq {
    type Id: Copy;
    fn upload(renderer: &mut ActiveRenderer, elements: &[Self]) -> anyhow::Result<Self::Id>;
    fn free(renderer: &mut ActiveRenderer, id: Self::Id);
}

impl Upload for WorldVertex {
    type Id = MeshId;

    fn upload(renderer: &mut ActiveRenderer, elements: &[Self]) -> anyhow::Result<MeshId> {
        renderer.upload_mesh(elements)
    }

    fn free(renderer: &mut ActiveRenderer, id: MeshId) {
        renderer.free_mesh(id);
    }
}

impl Upload for LineSegment {
    type Id = LineMeshId;

    fn upload(renderer: &mut ActiveRenderer, elements: &[Self]) -> anyhow::Result<LineMeshId> {
        renderer.upload_lines(elements)
    }

    fn free(renderer: &mut ActiveRenderer, id: LineMeshId) {
        renderer.free_lines(id);
    }
}

/// One uploaded mesh, kept while its elements stay the same.
struct Slot<T: Upload> {
    mesh: Option<T::Id>,
    built: Vec<T>,
    origin: IVec3,
    /// The next frame's elements, built here to keep the room.
    scratch: Vec<T>,
}

impl<T: Upload> Default for Slot<T> {
    fn default() -> Self {
        Self {
            mesh: None,
            built: Vec::new(),
            origin: IVec3::ZERO,
            scratch: Vec::new(),
        }
    }
}

impl<T: Upload> Slot<T> {
    fn update(&mut self, renderer: &mut ActiveRenderer, vertices: Vec<T>, origin: IVec3) {
        if vertices.is_empty() {
            self.release(renderer);
            return;
        }
        if self.mesh.is_some() && self.origin == origin && self.built == vertices {
            return;
        }
        self.release(renderer);
        match T::upload(renderer, &vertices) {
            Ok(mesh) => {
                self.mesh = Some(mesh);
                self.built = vertices;
                self.origin = origin;
            }
            Err(e) => melon_base::warn!("Gizmo mesh failed: {e:#}"),
        }
    }

    /// [`Self::update`] with the vertices in `scratch`.
    fn update_from_scratch(&mut self, renderer: &mut ActiveRenderer, origin: IVec3) {
        if self.scratch.is_empty() {
            self.release(renderer);
            return;
        }
        if self.mesh.is_some() && self.origin == origin && self.built == self.scratch {
            return;
        }
        self.release(renderer);
        match T::upload(renderer, &self.scratch) {
            Ok(mesh) => {
                self.mesh = Some(mesh);
                std::mem::swap(&mut self.built, &mut self.scratch);
                self.origin = origin;
            }
            Err(e) => melon_base::warn!("Gizmo mesh failed: {e:#}"),
        }
    }

    fn release(&mut self, renderer: &mut ActiveRenderer) {
        if let Some(mesh) = self.mesh.take() {
            T::free(renderer, mesh);
        }
        self.built.clear();
    }
}

impl Slot<LineSegment> {
    fn lines(&self, style: LineStyle) -> Option<LineDraw> {
        Some(LineDraw {
            mesh: self.mesh?,
            model: Mat4::IDENTITY,
            origin: self.origin,
            style,
        })
    }
}

impl Slot<WorldVertex> {
    fn draw(&self, atlas: TextureId, layer: RenderLayer, blend: Blending) -> Option<EntityDraw> {
        Some(EntityDraw {
            item: "",
            pack: melon_render::PackId::None,
            scroll: None,
            alpha: 1.0,
            mesh: self.mesh?,
            atlas,
            model: Mat4::IDENTITY,
            origin: self.origin,
            layer,
            blend,
            light: None,
            overlay: 0.0,
            glint: melon_render::Glint::None,
        })
    }
}

impl GizmoMesh {
    /// `gizmos` seen from `camera`, looking along `forward`: the lines and
    /// points into `lines`, the rest into `out`. Text needs `text`; without
    /// it, none is drawn.
    pub(super) fn draw(
        &mut self,
        renderer: &mut ActiveRenderer,
        gizmos: &Gizmos,
        (camera, forward): (DVec3, Vec3),
        text: Option<TextView<'_>>,
        out: &mut Vec<EntityDraw>,
        lines: &mut Vec<LineDraw>,
    ) {
        let origin = camera.floor().as_ivec3();
        let white = renderer.white_texture();
        let [opaque, see_through] = &mut self.lines;
        let view = (camera, forward.as_dvec3());
        line_segments(
            gizmos,
            origin,
            view,
            [&mut opaque.scratch, &mut see_through.scratch],
        );
        for slot in &mut self.lines {
            slot.update_from_scratch(renderer, origin);
        }
        let fills = fill_quads(&gizmos.fills, origin);
        self.fills.update(renderer, fills, origin);
        let mut pages: Vec<(TextureId, Vec<WorldVertex>)> = Vec::new();
        if let Some(view) = text {
            text_quads(&gizmos.texts, origin, view, &mut pages);
        }
        self.texts.retain_mut(|(texture, slot)| {
            if pages.iter().any(|(t, _)| t == texture) {
                true
            } else {
                slot.release(renderer);
                false
            }
        });
        for (texture, vertices) in pages {
            let at = if let Some(at) = self.texts.iter().position(|(t, _)| *t == texture) {
                at
            } else {
                self.texts.push((texture, Slot::default()));
                self.texts.len() - 1
            };
            self.texts[at].1.update(renderer, vertices, origin);
        }
        lines.extend(self.lines[0].lines(LineStyle::Opaque));
        lines.extend(self.lines[1].lines(LineStyle::TranslucentNoDepthWrite));
        out.extend(
            self.fills
                .draw(white, RenderLayer::Shadows, Blending::Translucent),
        );
        for (texture, slot) in &self.texts {
            out.extend(slot.draw(*texture, RenderLayer::Entities, Blending::Text));
        }
    }

    /// Only `gizmos`' opaque lines and points, drawn over everything after
    /// the hand ([`LineStyle::Hud`]).
    pub(super) fn draw_hud(
        &mut self,
        renderer: &mut ActiveRenderer,
        gizmos: &Gizmos,
        (camera, forward): (DVec3, Vec3),
        lines: &mut Vec<LineDraw>,
    ) {
        let origin = camera.floor().as_ivec3();
        let [opaque, see_through] = &mut self.lines;
        let view = (camera, forward.as_dvec3());
        line_segments(
            gizmos,
            origin,
            view,
            [&mut opaque.scratch, &mut see_through.scratch],
        );
        opaque.update_from_scratch(renderer, origin);
        lines.extend(opaque.lines(LineStyle::Hud));
    }

    pub(super) fn release(&mut self, renderer: &mut ActiveRenderer) {
        for slot in &mut self.lines {
            slot.release(renderer);
        }
        self.fills.release(renderer);
        for (_, mut slot) in self.texts.drain(..) {
            slot.release(renderer);
        }
    }
}

/// Both sides of each filled quad, relative to `origin`.
fn fill_quads(fills: &[Fill], origin: IVec3) -> Vec<WorldVertex> {
    let origin = origin.as_dvec3();
    let mut out = Vec::with_capacity(fills.len() * 8);
    for fill in fills {
        let q = fill
            .corners
            .map(|p| WorldVertex::rgba((p - origin).as_vec3().to_array(), [0.0, 0.0], fill.color));
        out.extend_from_slice(&q);
        out.extend_from_slice(&[q[3], q[2], q[1], q[0]]);
    }
    out
}

/// `GizmoFeatureRenderer.buildTexts`: each text laid out by the font, at
/// `scale / 16` blocks a pixel, turned to the camera; one vertex list per
/// font page.
fn text_quads(
    texts: &[WorldText],
    origin: IVec3,
    view: TextView<'_>,
    pages: &mut Vec<(TextureId, Vec<WorldVertex>)>,
) {
    let origin = origin.as_dvec3();
    let mut list = DrawList::new();
    for text in texts {
        list.clear();
        let width = view.font.text_width(&text.text);
        view.font.push_text_flat(
            &mut list,
            view.pages,
            &text.text,
            -width / 2.0,
            0.0,
            text.color,
        );
        let pixel = text.scale / 16.0;
        let at = (text.at - origin).as_vec3();
        let place = |v: &Vertex| {
            let p = at + view.right * (v.pos[0] * pixel) - view.up * (v.pos[1] * pixel);
            WorldVertex::rgba8(p.to_array(), v.uv, v.color)
        };
        for call in &list.calls {
            let from = (call.first / 6 * 4) as usize;
            let quads = &list.vertices[from..from + (call.count / 6 * 4) as usize];
            let at = if let Some(at) = pages.iter().position(|(t, _)| *t == call.texture) {
                at
            } else {
                pages.push((call.texture, Vec::new()));
                pages.len() - 1
            };
            for quad in quads.as_chunks::<4>().0 {
                let q = [
                    place(&quad[0]),
                    place(&quad[1]),
                    place(&quad[2]),
                    place(&quad[3]),
                ];
                pages[at].1.extend_from_slice(&q);
                pages[at].1.extend_from_slice(&[q[3], q[2], q[1], q[0]]);
            }
        }
    }
}

/// Whether `color` is in `DrawableGizmoPrimitives`' opaque group.
fn is_opaque(color: [f32; 4]) -> bool {
    melon_world::mesh::unorm8(color[3]) == u8::MAX
}

/// The lines and points as [`LineSegment`]s relative to `origin`, the
/// opaque ones into `out[0]`, the see-through ones into `out[1]`. A line is
/// cut off where it passes the near plane `camera` sees along `forward`
/// (`GizmoFeatureRenderer.buildLines`); one wholly behind it is left out.
fn line_segments(
    gizmos: &Gizmos,
    origin: IVec3,
    (camera, forward): (DVec3, DVec3),
    mut out: [&mut Vec<LineSegment>; 2],
) {
    let origin = origin.as_dvec3();
    let ahead = |p: DVec3| (p - camera).dot(forward);
    for out in &mut out {
        out.clear();
    }
    // Lines come in runs of one colour and width (a box's twelve edges):
    // the segment's style and its group are worked out once per run.
    let mut style: Option<([f32; 4], f32, LineSegment, usize)> = None;
    for line in &gizmos.lines {
        let (mut a, mut b) = (line.a, line.b);
        let (behind_a, behind_b) = (ahead(a) < NEAR, ahead(b) < NEAR);
        if behind_a && behind_b {
            continue;
        }
        if behind_a || behind_b {
            let denom = ahead(b) - ahead(a);
            if denom.abs() < 1.0e-9 {
                continue;
            }
            let cut = a.lerp(b, ((NEAR - ahead(a)) / denom).clamp(0.0, 1.0));
            if behind_a {
                a = cut;
            } else {
                b = cut;
            }
        }
        let (a, b) = ((a - origin).as_vec3(), (b - origin).as_vec3());
        let (segment, group) = match style {
            Some((color, width, segment, group)) if (color, width) == (line.color, line.width) => {
                (segment, group)
            }
            _ => {
                let segment = LineSegment::style(line.color, line.width);
                let group = usize::from(!is_opaque(line.color));
                style = Some((line.color, line.width, segment, group));
                (segment, group)
            }
        };
        // `extend` with the `Option` costs a reserve per line.
        if let Some(segment) = LineSegment::line(a, b, segment) {
            out[group].push(segment);
        }
    }
    for point in &gizmos.points {
        let at = (point.at - origin).as_vec3();
        let group = usize::from(!is_opaque(point.color));
        out[group].push(LineSegment::point(at, point.color, point.size));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_segments(
        gizmos: &Gizmos,
        opaque: bool,
        origin: IVec3,
        view: (DVec3, DVec3),
    ) -> Vec<LineSegment> {
        let stale = LineSegment::point(Vec3::splat(9.0), [1.0; 4], 1.0);
        let mut out = [vec![stale], vec![stale]];
        let [first, second] = &mut out;
        super::line_segments(gizmos, origin, view, [first, second]);
        let [opaque_out, see_through] = out;
        if opaque { opaque_out } else { see_through }
    }

    fn cube() -> Aabb {
        Aabb {
            min: DVec3::ZERO,
            max: DVec3::ONE,
        }
    }

    /// Times 250 mobs' hitboxes (box, eye band, look arrow, feet). Run with
    /// `cargo test --profile fast --lib hitbox_segments_time -- --ignored --nocapture`.
    #[test]
    #[ignore = "a timing run, by hand"]
    fn hitbox_segments_time() {
        let mut gizmos = Gizmos::default();
        let mut out = [Vec::new(), Vec::new()];
        let rounds = 500;
        let started = std::time::Instant::now();
        for round in 0..rounds {
            gizmos.clear();
            for i in 0..250 {
                let height = 64.0 + f64::from(round % 3);
                let at = DVec3::new(f64::from(i % 16), height, f64::from(i / 16));
                let bounds = Aabb {
                    min: at,
                    max: at + DVec3::new(0.6, 1.8, 0.6),
                };
                gizmos.cuboid(&bounds, [1.0; 4], DEFAULT_WIDTH);
                gizmos.point(at, [1.0; 4], 2.0);
                gizmos.cuboid(&bounds, [1.0, 0.0, 0.0, 1.0], DEFAULT_WIDTH);
                gizmos.arrow(at, at + DVec3::X * 2.0, [0.0, 0.0, 1.0, 1.0], DEFAULT_WIDTH);
            }
        }
        let built = started.elapsed() / rounds;
        let view = (DVec3::new(8.0, 70.0, -20.0), DVec3::Z);
        let started = std::time::Instant::now();
        for _ in 0..rounds {
            let [opaque, see_through] = &mut out;
            super::line_segments(&gizmos, IVec3::ZERO, view, [opaque, see_through]);
        }
        eprintln!(
            "gizmos {built:?}, segments {:?} per frame, {} segments",
            started.elapsed() / rounds,
            out[0].len() + out[1].len()
        );
    }

    #[test]
    fn a_cuboid_is_twelve_line_segments() {
        let mut gizmos = Gizmos::default();
        gizmos.cuboid(&cube(), [1.0; 4], DEFAULT_WIDTH);
        assert_eq!(gizmos.len(), 12);
        let camera = (DVec3::new(0.5, 0.5, -5.0), DVec3::Z);
        let segments = line_segments(&gizmos, true, IVec3::ZERO, camera);
        assert_eq!(segments.len(), 12);
        assert_eq!(
            line_segments(&gizmos, false, IVec3::ZERO, camera),
            [] as [melon_world::mesh::LineSegment; 0]
        );
        for s in &segments {
            assert_eq!(s.width, 40, "2.5 px in sixteenths");
        }
    }

    #[test]
    fn lines_are_cut_off_at_the_near_plane() {
        let mut gizmos = Gizmos::default();
        gizmos.line(
            DVec3::new(0.0, 0.0, -3.0),
            DVec3::new(0.0, 0.0, 3.0),
            [1.0; 4],
            1.0,
        );
        gizmos.line(
            DVec3::new(0.0, 1.0, -3.0),
            DVec3::new(0.0, 1.0, -1.0),
            [1.0; 4],
            1.0,
        );
        let segments = line_segments(&gizmos, true, IVec3::ZERO, (DVec3::ZERO, DVec3::Z));
        assert_eq!(segments.len(), 1, "the line wholly behind is left out");
        let near = segments[0].a[2].min(segments[0].b[2]);
        assert!((near - NEAR.nearest_as::<f32>()).abs() < 1.0e-6, "{near}");
    }

    #[test]
    fn see_through_lines_and_points_go_to_their_own_group() {
        let mut gizmos = Gizmos::default();
        gizmos.line(DVec3::ZERO, DVec3::X, [1.0, 0.0, 0.0, 0.5], 1.0);
        gizmos.point(DVec3::new(0.0, 0.0, 2.0), [1.0; 4], 2.0);
        let camera = (DVec3::new(0.0, 0.0, -5.0), DVec3::Z);
        let opaque = line_segments(&gizmos, true, IVec3::ZERO, camera);
        let see_through = line_segments(&gizmos, false, IVec3::ZERO, camera);
        assert_eq!((opaque.len(), see_through.len()), (1, 1));
        assert_eq!((opaque[0].point, see_through[0].point), (1, 0));
    }

    #[test]
    fn a_structure_box_shows_its_axes_at_the_lowest_corner() {
        let mut gizmos = Gizmos::default();
        gizmos.cornered_cuboid(&cube(), [1.0; 4], DEFAULT_WIDTH);
        assert_eq!(gizmos.lines.len(), 12);
        let dim = |line: &Line| line.color.map(|channel| channel < 0.9);
        let coloured: Vec<_> = gizmos
            .lines
            .iter()
            .filter(|line| dim(line).contains(&true))
            .collect();
        assert_eq!(coloured.len(), 3);
        for line in coloured {
            assert_eq!(line.a, cube().min);
            let along = (line.b - line.a).to_array();
            let across = along.map(|length| length <= 0.0);
            assert_eq!(dim(line)[..3], across);
        }
    }

    #[test]
    fn an_arrows_barbs_are_a_tenth_of_it_back_and_out() {
        let mut gizmos = Gizmos::default();
        gizmos.arrow(
            DVec3::ZERO,
            DVec3::new(2.0, 0.0, 0.0),
            [1.0; 4],
            DEFAULT_WIDTH,
        );
        assert_eq!(gizmos.len(), 5);
        for barb in &gizmos.lines[1..] {
            assert_eq!(barb.b, DVec3::new(2.0, 0.0, 0.0));
            let back = barb.a - barb.b;
            assert!((back.x + 0.2).abs() < 1.0e-6, "{back}");
            assert!((back.y.abs() + back.z.abs() - 0.2).abs() < 1.0e-6, "{back}");
        }
    }
}
