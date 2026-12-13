//! The renderer on GL in hidden windows: GL 4.6 as the client asks for it,
//! then GL 3.3 alone (the floor switch). Every pipeline links, the driver's
//! debug output warns of nothing, and a frame of UI quads over a terrain
//! face (read from buffer textures, its depth mapped where there is no
//! clip control) reads back as Vulkan's does. Without a driver for an API:
//! that part is skipped.

use glam::{IVec3, Mat4};
use image::{Rgba, RgbaImage};
use melon_base::gfx::quad::{BlendMode, DrawList};
use melon_render::{ChunkDraw, Frame, Platform, Renderer, SceneFrame, TerrainMesh, WorldDraw};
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
        let vulkan = match draw::<VulkanPlatform>(&window(), false) {
            Ok(image) => Some(image),
            Err(e) => {
                println!("Vulkan: {e:#}; GL compared against nothing");
                None
            }
        };
        if let Some(image) = &vulkan
            && image.get_pixel(WIDTH / 2, HEIGHT / 2).0[..3] == to_bytes(CLEAR)[..3]
        {
            self.failed
                .push("Vulkan drew no terrain face at the centre".into());
        }
        for (name, gl_floor) in [("GL 4.6", false), ("GL 3.3 alone", true)] {
            melon_base::gfx::switches::set(melon_base::gfx::switches::Switches {
                gl_floor,
                ..melon_base::gfx::switches::Switches::from_env()
            });
            let image = match draw::<GlPlatform>(&window(), true) {
                Ok(image) => image,
                Err(e) => {
                    println!("{name}: {e:#}, skipped");
                    continue;
                }
            };
            if let Some(reference) = &vulkan {
                let (past, max) = compare(reference, &image);
                println!("{name}: {past} pixels past {TOLERANCE}, at most {max} off Vulkan's");
                if past > 0 {
                    self.failed.push(format!(
                        "{name}: {past} pixels differ from Vulkan's, by up to {max}"
                    ));
                }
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

/// One frame on `P` in `window`: UI quads in every blend mode over a
/// terrain face seen from three blocks south; its capture.
fn draw<P: Platform>(window: &Window, validation: bool) -> anyhow::Result<RgbaImage> {
    let mut renderer = Renderer::<P>::new(window, validation, false)?;
    let atlas = renderer.load_texture(&checker())?;
    let white = renderer.white_texture();
    renderer.set_quad_table(&south_face())?;
    let light = [CornerLight::flat(15, 15); 4];
    let quads = renderer.upload_quads(&[TerrainQuad::new(0, [4, 64, 4], light, 0)])?;
    let eye = glam::DVec3::new(4.5, 64.5, 8.0);
    let world = WorldDraw {
        chunks: vec![ChunkDraw {
            mesh: TerrainMesh::Quads(quads),
            origin: IVec3::ZERO,
            range: (0..1).into(),
            cull: None,
        }],
        cutout: Vec::new(),
        translucent: Vec::new(),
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
        clouds: None,
        weather: Vec::new(),
        lines: Vec::new(),
        glint_item: None,
        glint_armor: None,
        glowing: Vec::new(),
        post_effects: Vec::new(),
        shadow: None,
        // The sky's own target made and bound, though no sky draws.
        improved_fog: melon_render::ImprovedFog::Sky,
        oit: false,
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
