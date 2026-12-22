//! The renderer on GL in hidden windows: GL 4.6 as the client asks for it,
//! then GL 3.3 alone (the floor switch). Every pipeline links, the driver's
//! debug output warns of nothing, and a frame of UI quads over a terrain
//! face (read from buffer textures, its depth mapped where there is no
//! clip control) reads back as Vulkan's does. So does the frame with a
//! translucent face in front and a cloud beside it, drawn
//! order-independently (`pass::oit`, the cloud from its own target through
//! every stage), which for one layer is also the picture drawn without: on
//! each API.
//! Without a driver for an API: that part is skipped.

use glam::{IVec3, Mat4};
use image::{Rgba, RgbaImage};
use melon_base::gfx::quad::{BlendMode, DrawList};
use melon_render::{
    Blending, ChunkDraw, CloudDraw, EntityDraw, Frame, Glint, MeshId, PackId, Platform,
    RenderLayer, Renderer, SceneFrame, TerrainMesh, WorldDraw,
};
use melon_render_opengl::GlPlatform;
use melon_render_vulkan::VulkanPlatform;
use melon_world::fog::FogData;
use melon_world::lightmap::LightmapParams;
use melon_world::mesh::{CornerLight, TerrainQuad, WorldVertex};
use miraculix::cast::Cast;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
const CLEAR: [f32; 4] = [0.5, 0.7, 1.0, 1.0];

/// A channel may differ by this much (rounding of the depth mapping and
/// the blend).
const TOLERANCE: u8 = 2;

fn main() {
    melon_base::gfx::vulkan::loader::driver_defaults();
    let event_loop = EventLoop::new().expect("an event loop");
    let mut check = Check {
        ran: false,
        failed: Vec::new(),
    };
    event_loop.run_app(&mut check).expect("the event loop");
    if check.failed.is_empty() {
        println!("gl_check: passed");
    } else {
        for failure in &check.failed {
            println!("FAILED {failure}");
        }
        std::process::exit(1);
    }
}

struct Check {
    ran: bool,
    failed: Vec<String>,
}

impl ApplicationHandler for Check {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.ran {
            self.ran = true;
            self.run(event_loop);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

impl Check {
    fn run(&mut self, event_loop: &ActiveEventLoop) {
        let window = || {
            event_loop
                .create_window(
                    Window::default_attributes()
                        .with_visible(false)
                        .with_inner_size(PhysicalSize::new(WIDTH, HEIGHT)),
                )
                .expect("a hidden window")
        };
        let vulkan = match draw_both::<VulkanPlatform>(&window(), false) {
            Ok(images) => Some(images),
            Err(e) => {
                println!("Vulkan: {e:#}; GL compared against nothing");
                None
            }
        };
        if let Some((image, oit)) = &vulkan {
            if image.get_pixel(WIDTH / 2, HEIGHT / 2).0[..3] == to_bytes(CLEAR)[..3] {
                self.failed
                    .push("Vulkan drew no terrain face at the centre".into());
            }
            self.expect_same("Vulkan's order-independent frame", (oit, image), true);
        }
        for (name, gl_floor) in [("GL 4.6", false), ("GL 3.3 alone", true)] {
            melon_base::gfx::switches::set(melon_base::gfx::switches::Switches {
                gl_floor,
                ..melon_base::gfx::switches::Switches::from_env()
            });
            let (image, oit) = match draw_both::<GlPlatform>(&window(), true) {
                Ok(images) => images,
                Err(e) => {
                    println!("{name}: {e:#}, skipped");
                    continue;
                }
            };
            self.expect_same(
                &format!("{name}'s order-independent frame"),
                (&oit, &image),
                true,
            );
            if let Some((reference, reference_oit)) = &vulkan {
                self.expect_same(name, (&image, reference), false);
                self.expect_same(
                    &format!("{name}, order-independent"),
                    (&oit, reference_oit),
                    false,
                );
            } else {
                println!("{name}: every pipeline linked, a frame captured");
            }
        }
        let warnings = melon_base::gfx::opengl::context::debug_warnings();
        if warnings > 0 {
            self.failed.push(format!(
                "the GL driver's debug output warned {warnings} times"
            ));
        }
    }
}

impl Check {
    /// `image` read back as `reference` does: as drawn without
    /// order-independent transparency (`classic`), or Vulkan's.
    fn expect_same(
        &mut self,
        name: &str,
        (image, reference): (&RgbaImage, &RgbaImage),
        classic: bool,
    ) {
        let what = if classic { "drawn without" } else { "Vulkan's" };
        let (past, max) = compare(reference, image);
        println!("{name}: {past} pixels past {TOLERANCE}, at most {max} off {what}");
        if past > 0 {
            self.failed.push(format!(
                "{name}: {past} pixels differ from {what}, by up to {max}"
            ));
        }
    }
}

/// Pixels whose channels differ past [`TOLERANCE`], and the largest
/// difference.
fn compare(a: &RgbaImage, b: &RgbaImage) -> (usize, u8) {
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

/// A translucent cloud face a quarter block in front of [`south_face`], to
/// the right of [`translucent_face`] and clear of it.
fn cloud_face() -> [WorldVertex; 4] {
    [(0.7, 0.8), (0.7, 0.3), (1.3, 0.3), (1.3, 0.8)]
        .map(|(x, y)| WorldVertex::rgba([x, y, 1.25], [0.0, 0.0], [1.0, 0.9, 0.8, 0.6]))
}

/// The clouds' draw of `mesh` at `origin`, untextured, as
/// `atmosphere.rs` makes it.
fn cloud_draw(mesh: MeshId, white: melon_base::gfx::TextureId, origin: IVec3) -> CloudDraw {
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

/// [`draw`]'s frame on `P`, then with order-independent transparency.
fn draw_both<P: Platform>(
    window: &Window,
    validation: bool,
) -> anyhow::Result<(RgbaImage, RgbaImage)> {
    Ok((
        draw::<P>(window, validation, false)?,
        draw::<P>(window, validation, true)?,
    ))
}

/// One frame on `P` in `window`: UI quads in every blend mode over a
/// terrain face seen from three blocks south, a translucent one in front
/// of it and a cloud beside that, drawn order-independently with `oit`;
/// its capture.
fn draw<P: Platform>(window: &Window, validation: bool, oit: bool) -> anyhow::Result<RgbaImage> {
    let mut renderer = Renderer::<P>::new(window, validation, false)?;
    let atlas = renderer.load_texture(&checker())?;
    let white = renderer.white_texture();
    renderer.set_quad_table(&south_face())?;
    let light = [CornerLight::flat(15, 15); 4];
    let quads = renderer.upload_quads(&[TerrainQuad::new(0, [4, 64, 4], light, 0)])?;
    let glass: MeshId = renderer.upload_mesh(&translucent_face())?;
    let cloud: MeshId = renderer.upload_mesh(&cloud_face())?;
    let eye = glam::DVec3::new(4.5, 64.5, 8.0);
    let world = WorldDraw {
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
            range: (0..4).into(),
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
        post_effects: Vec::new(),
        shadow: None,
        // The sky's own target made and bound, though no sky draws.
        improved_fog: melon_render::ImprovedFog::Sky,
        oit,
    };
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
    let (width, height) = renderer.framebuffer_size();
    for frame in 0..30 {
        if frame == 2 {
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
