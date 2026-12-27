//! The frame the platforms' window checks (`gl_check`, `dx12_check`,
//! `dx11_check`) draw and compare: UI quads in every blend mode over a
//! terrain face, a translucent one in front of it and a cloud beside that.

use std::path::Path;

use glam::{IVec3, Mat4};
use image::{Rgba, RgbaImage};
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::{BlendMode, DrawList};
use melon_render::{
    Blending, ChunkDraw, CloudDraw, EntityDraw, Frame, Glint, MeshId, PackId, Platform, QuadMeshId,
    RenderLayer, Renderer, SceneFrame, SectionDraw, SectionRecord, TerrainMesh, WorldDraw,
};
use melon_world::fog::FogData;
use melon_world::lightmap::LightmapParams;
use melon_world::mesh::{CornerLight, TerrainQuad, WorldVertex};
use melon_world::terrain::FACINGS;
use miraculix::cast::Cast;
use winit::dpi::PhysicalSize;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

pub(crate) const WIDTH: u32 = 320;
pub(crate) const HEIGHT: u32 = 240;
pub(crate) const CLEAR: [f32; 4] = [0.5, 0.7, 1.0, 1.0];

/// A channel may differ by this much (rounding of the depth mapping and
/// the blend).
pub(crate) const TOLERANCE: u8 = 2;

/// How the frame is drawn.
#[derive(Clone, Copy, Default)]
pub(crate) struct How<'a> {
    pub(crate) validation: bool,
    /// Order-independent transparency.
    pub(crate) oit: bool,
    /// The terrain face as a section the GPU expands, where the renderer
    /// does; the frame fails where it doesn't.
    pub(crate) sections: bool,
    /// The post chain `chain.rs` writes over the frame, from this folder.
    pub(crate) post: Option<&'a Path>,
    /// Anti-aliasing over the world, before the UI.
    pub(crate) aa: melon_render::aa::Method,
    /// A second translucent quad behind the terrain face, which hides a
    /// part of it: what tests against the scene's depth leaves that out.
    pub(crate) behind: bool,
}

/// The chain's id.
const CHAIN: &str = "minecraft:check";

/// Gives `renderer` the chain under `root`.
fn load_chain<P: Platform>(renderer: &mut Renderer<P>, root: &Path) -> anyhow::Result<()> {
    let (chains, _) = Renderer::<P>::pack_post_chains(root);
    anyhow::ensure!(chains.len() == 1, "the post chain doesn't load");
    if let Some((id, e)) = renderer.set_post_chains(chains, None).pop() {
        return Err(e.context(id));
    }
    Ok(())
}

pub(crate) fn hidden_window(event_loop: &ActiveEventLoop) -> Window {
    event_loop
        .create_window(
            Window::default_attributes()
                .with_visible(false)
                .with_inner_size(PhysicalSize::new(WIDTH, HEIGHT)),
        )
        .expect("a hidden window")
}

/// Whether the terrain face covers the centre of `image`.
pub(crate) fn has_terrain(image: &RgbaImage) -> bool {
    image.get_pixel(WIDTH / 2, HEIGHT / 2).0[..3] != to_bytes(CLEAR)[..3]
}

/// Pixels whose channels differ past [`TOLERANCE`], and the largest
/// difference.
pub(crate) fn compare(a: &RgbaImage, b: &RgbaImage) -> (usize, u8) {
    assert_eq!(a.dimensions(), b.dimensions(), "captures of one size");
    let mut past = 0;
    let mut max = 0;
    for (p, q) in a.pixels().zip(b.pixels()) {
        let d = (0..3).map(|k| p.0[k].abs_diff(q.0[k])).max().unwrap_or(0);
        max = max.max(d);
        if d > TOLERANCE {
            past += 1;
        }
    }
    (past, max)
}

fn to_bytes(color: [f32; 4]) -> [u8; 4] {
    color.map(|c| (c * 255.0).round().saturating_as::<u8>())
}

/// A 16 x 16 checker of colours, every texel its own.
fn checker() -> RgbaImage {
    RgbaImage::from_fn(16, 16, |x, y| {
        let on = (x / 4 + y / 4) % 2 == 0;
        Rgba([
            (x * 16).wrapping_as::<u8>(),
            (y * 16).wrapping_as::<u8>(),
            if on { 255 } else { 40 },
            255,
        ])
    })
}

/// A block's south face (+Z), corners as the quad table holds them.
fn south_face() -> [WorldVertex; 4] {
    [(0.0, 1.0), (0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]
        .map(|(x, y)| WorldVertex::new([x, y, 1.0], [x, 1.0 - y], [0.9, 0.8, 1.0]))
}

/// A translucent quad half a block in front of [`south_face`], over its
/// left side and what lies beside it.
fn translucent_face() -> [WorldVertex; 4] {
    [(-0.3, 0.9), (-0.3, 0.2), (0.6, 0.2), (0.6, 0.9)]
        .map(|(x, y)| WorldVertex::rgba([x, y, 1.5], [x.abs(), 1.0 - y], [0.4, 1.0, 0.6, 0.5]))
}

/// A translucent quad half a block behind [`south_face`], under its right
/// side and what lies beside it.
fn face_behind() -> [WorldVertex; 4] {
    [(0.3, 0.6), (0.3, 0.1), (1.4, 0.1), (1.4, 0.6)]
        .map(|(x, y)| WorldVertex::rgba([x, y, 0.5], [x.fract(), 1.0 - y], [1.0, 0.5, 0.3, 0.5]))
}

/// A translucent cloud face a quarter block in front of [`south_face`], to
/// the right of [`translucent_face`] and clear of it.
fn cloud_face() -> [WorldVertex; 4] {
    [(0.7, 0.8), (0.7, 0.3), (1.3, 0.3), (1.3, 0.8)]
        .map(|(x, y)| WorldVertex::rgba([x, y, 1.25], [0.0, 0.0], [1.0, 0.9, 0.8, 0.6]))
}

/// The clouds' draw of `mesh` at `origin`, untextured, as
/// `atmosphere.rs` makes it.
fn cloud_draw(mesh: MeshId, white: TextureId, origin: IVec3) -> CloudDraw {
    CloudDraw {
        draw: EntityDraw {
            item: "",
            mesh,
            atlas: white,
            model: Mat4::IDENTITY,
            origin,
            layer: RenderLayer::Atmosphere,
            blend: Blending::Translucent,
            light: None,
            overlay: 0.0,
            glint: Glint::None,
            alpha: 1.0,
            scroll: None,
            pack: PackId::None,
        },
        color: [1.0; 4],
    }
}

/// UI quads in every blend mode, over the bottom of the frame.
fn quads_in_every_blend(atlas: TextureId, white: TextureId) -> DrawList {
    let mut ui = DrawList::new();
    ui.push_sprite(atlas, 8.0, 8.0, 48.0, 48.0);
    for (i, blend) in [
        BlendMode::Alpha,
        BlendMode::Invert,
        BlendMode::Additive,
        BlendMode::Vignette,
    ]
    .into_iter()
    .enumerate()
    {
        ui.set_blend(blend);
        let x = 8.0 + 52.0 * i.nearest_as::<f32>();
        ui.push_fill(white, x, 170.0, 48.0, 48.0, [0.6, 0.3, 0.2, 0.7]);
    }
    ui
}

/// `world`'s one terrain quad as a section the GPU expands.
fn as_section<P: Platform>(
    renderer: &mut Renderer<P>,
    world: &mut WorldDraw,
    quads: QuadMeshId,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        renderer.expands_terrain(),
        "the terrain isn't expanded on the GPU"
    );
    // The one quad in the last facing group, every group shown.
    let mut ends = [0; FACINGS];
    ends[FACINGS - 1] = 1;
    let record = SectionRecord {
        origin: IVec3::ZERO,
        bottom: 64,
        layers: [Some((quads, ends)), None],
    };
    renderer.set_section_record(0, &record);
    let block = renderer
        .quad_block(quads)
        .ok_or_else(|| anyhow::anyhow!("quads in no block"))?;
    let shown = (1 << FACINGS) - 1;
    world.chunks.clear();
    world.sections = vec![SectionDraw::new(0, false, shown, block, 1)];
    world.section_slots = 1;
    Ok(())
}

/// One frame on `P` in `window`: UI quads in every blend mode over a
/// terrain face seen from three blocks south, a translucent one in front
/// of it and a cloud beside that, drawn as `how` says; its capture.
pub(crate) fn draw<P: Platform>(window: &Window, how: How<'_>) -> anyhow::Result<RgbaImage> {
    let mut renderer = Renderer::<P>::new(window, how.validation, false)?;
    if let Some(root) = how.post {
        load_chain(&mut renderer, root)?;
    }
    renderer.set_antialiasing(how.aa);
    let atlas = renderer.load_texture(&checker())?;
    let white = renderer.white_texture();
    renderer.set_quad_table(&south_face())?;
    let light = [CornerLight::flat(15, 15); 4];
    let quads = renderer.upload_quads(&[TerrainQuad::new(0, [4, 64, 4], light, 0)])?;
    // Back to front.
    let mut glass_quads = Vec::with_capacity(8);
    if how.behind {
        glass_quads.extend(face_behind());
    }
    glass_quads.extend(translucent_face());
    let glass_vertices = u32::try_from(glass_quads.len())?;
    let glass: MeshId = renderer.upload_mesh(&glass_quads)?;
    let cloud: MeshId = renderer.upload_mesh(&cloud_face())?;
    let eye = glam::DVec3::new(4.5, 64.5, 8.0);
    let mut world = WorldDraw {
        chunks: vec![ChunkDraw {
            mesh: TerrainMesh::Quads(quads),
            origin: IVec3::ZERO,
            range: (0..1).into(),
            cull: None,
        }],
        cutout: Vec::new(),
        translucent: vec![ChunkDraw {
            mesh: TerrainMesh::Vertices(glass),
            origin: IVec3::new(4, 64, 4),
            range: (0..glass_vertices).into(),
            cull: None,
        }],
        sections: Vec::new(),
        atlas,
        // Looking north (-Z), as a right-handed view does unturned.
        view: Mat4::IDENTITY,
        eye,
        game_time: 0.0,
        fov_y_degrees: 70.0,
        hand_fov_y_degrees: 70.0,
        far: 64.0,
        ambient: [1.0; 3],
        lightmap: LightmapParams::overworld([1.0; 3], 0.0),
        fog: FogData::NONE,
        cardinal: [1.0; 6],
        distortion: Mat4::IDENTITY,
        bob: Mat4::IDENTITY,
        section_slots: 0,
        pack: melon_render::PackWorld::default(),
    };
    if how.sections {
        as_section(&mut renderer, &mut world, quads)?;
    }
    let scene = SceneFrame {
        sky: None,
        world: Some(world),
        entities: Vec::new(),
        particles: Vec::new(),
        clouds: Some(cloud_draw(cloud, white, IVec3::new(4, 64, 4))),
        weather: Vec::new(),
        lines: Vec::new(),
        glint_item: None,
        glint_armor: None,
        glowing: Vec::new(),
        post_effects: how.post.map(|_| CHAIN.to_owned()).into_iter().collect(),
        shadow: None,
        // The sky's own target made and bound, though no sky draws.
        improved_fog: melon_render::ImprovedFog::Sky,
        oit: how.oit,
    };
    let ui = quads_in_every_blend(atlas, white);
    let (width, height) = renderer.framebuffer_size();
    // Temporal anti-aliasing has gathered a round of its jitter by then.
    let shot_at = match how.aa {
        melon_render::aa::Method::Taa(_) => 20,
        melon_render::aa::Method::Off
        | melon_render::aa::Method::Fxaa(_)
        | melon_render::aa::Method::Ssaa(_)
        | melon_render::aa::Method::Msaa(_) => 2,
    };
    for frame in 0..30 {
        if frame == shot_at {
            renderer.request_capture();
        }
        renderer.render(&Frame {
            scene: Some(&scene),
            ui: &ui,
            ui_size: (width.nearest_as::<f32>(), height.nearest_as::<f32>()),
            clear_color: CLEAR,
            blur: None,
            pictures: &[],
        })?;
        if let Some(shot) = renderer.take_capture() {
            return shot
                .into_rgba()
                .ok_or_else(|| anyhow::anyhow!("a capture without pixels"));
        }
    }
    anyhow::bail!("no capture in 30 frames")
}
