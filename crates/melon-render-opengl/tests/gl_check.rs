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

#[path = "../../melon-render/tests/frame/mod.rs"]
mod frame;

use frame::{How, TOLERANCE, compare, draw, has_terrain, hidden_window};
use image::RgbaImage;
use melon_render::Platform;
use melon_render::aa::{Method, Quality, Samples};
use melon_render_opengl::GlPlatform;
use melon_render_vulkan::VulkanPlatform;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::{Window, WindowId};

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

/// The pixels temporal anti-aliasing changes at the least once its jitter
/// has gone round: without the jitter only its sharpening is left, a few
/// dozen.
const TAA_EDGES: usize = 1000;

/// The pixels multisampling changes at the most beside order-independent
/// transparency: the edges, a few hundred, and none of what the terrain
/// hides of the quad behind it, over a thousand.
const MSAA_OIT_EDGES: usize = 800;

impl Check {
    fn run(&mut self, event_loop: &ActiveEventLoop) {
        let window = || hidden_window(event_loop);
        let vulkan = match draw_both::<VulkanPlatform>(&window(), false) {
            Ok(images) => Some(images),
            Err(e) => {
                println!("Vulkan: {e:#}; GL compared against nothing");
                None
            }
        };
        if let Some(Frames {
            plain,
            oit,
            fxaa,
            ssaa,
            ssaa_oit,
            msaa,
            msaa_oit,
            oit_behind,
            taa,
            taa_oit,
        }) = &vulkan
        {
            if !has_terrain(plain) {
                self.failed
                    .push("Vulkan drew no terrain face at the centre".into());
            }
            self.expect_same("Vulkan's order-independent frame", (oit, plain), true);
            self.expect_smoothed("Vulkan's FXAA frame", fxaa, plain);
            self.expect_smoothed("Vulkan's SSAA frame", ssaa, plain);
            self.expect_same(
                "Vulkan's supersampled order-independent frame",
                (ssaa_oit, ssaa),
                true,
            );
            self.expect_smoothed("Vulkan's MSAA frame", msaa, plain);
            self.expect_multisampled_oit("Vulkan", msaa_oit, oit_behind);
            self.expect_softened("Vulkan's TAA frame", (taa, plain), TAA_EDGES);
            self.expect_same(
                "Vulkan's temporal order-independent frame",
                (taa_oit, taa),
                true,
            );
        }
        for (name, gl_floor) in [("GL 4.6", false), ("GL 3.3 alone", true)] {
            melon_base::gfx::switches::set(melon_base::gfx::switches::Switches {
                gl_floor,
                ..melon_base::gfx::switches::Switches::from_env()
            });
            let Frames {
                plain: image,
                oit,
                fxaa,
                ssaa,
                ssaa_oit,
                msaa,
                msaa_oit,
                oit_behind,
                taa,
                taa_oit,
            } = match draw_both::<GlPlatform>(&window(), true) {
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
            self.expect_smoothed(&format!("{name}'s FXAA frame"), &fxaa, &image);
            self.expect_smoothed(&format!("{name}'s SSAA frame"), &ssaa, &image);
            self.expect_same(
                &format!("{name}'s supersampled order-independent frame"),
                (&ssaa_oit, &ssaa),
                true,
            );
            self.expect_smoothed(&format!("{name}'s MSAA frame"), &msaa, &image);
            self.expect_multisampled_oit(name, &msaa_oit, &oit_behind);
            self.expect_softened(&format!("{name}'s TAA frame"), (&taa, &image), TAA_EDGES);
            self.expect_same(
                &format!("{name}'s temporal order-independent frame"),
                (&taa_oit, &taa),
                true,
            );
            if let Some(reference) = &vulkan {
                self.expect_same(name, (&image, &reference.plain), false);
                self.expect_same(
                    &format!("{name}, order-independent"),
                    (&oit, &reference.oit),
                    false,
                );
                self.expect_same(&format!("{name}, FXAA"), (&fxaa, &reference.fxaa), false);
                self.expect_same(&format!("{name}, SSAA"), (&ssaa, &reference.ssaa), false);
                self.expect_same(&format!("{name}, MSAA"), (&msaa, &reference.msaa), false);
                self.expect_same(
                    &format!("{name}, MSAA order-independent"),
                    (&msaa_oit, &reference.msaa_oit),
                    false,
                );
                self.expect_same(&format!("{name}, TAA"), (&taa, &reference.taa), false);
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
    /// `smoothed` is `plain` with its edges softened: the terrain face is
    /// still there, some pixels changed, and most of the frame (the flat
    /// areas, the UI drawn after it) did not.
    fn expect_smoothed(&mut self, name: &str, smoothed: &RgbaImage, plain: &RgbaImage) {
        self.expect_softened(name, (smoothed, plain), 1);
    }

    /// Multisampling with order-independent transparency, whose stages
    /// test against the depth taken to one sample a pixel: the frame is
    /// the one without multisampling but along edges. What the terrain
    /// hides of the quad behind it stays hidden.
    fn expect_multisampled_oit(&mut self, name: &str, both: &RgbaImage, staged: &RgbaImage) {
        let name = format!("{name}'s multisampled order-independent frame");
        self.expect_smoothed(&name, both, staged);
        let (changed, _) = compare(staged, both);
        if changed > MSAA_OIT_EDGES {
            self.failed.push(format!(
                "{name}: {changed} pixels changed, more than its edges ({MSAA_OIT_EDGES})"
            ));
        }
    }

    /// [`Self::expect_smoothed`] with at least `edges` pixels changed:
    /// more than a pass that only sharpens or rounds would leave.
    fn expect_softened(
        &mut self,
        name: &str,
        (smoothed, plain): (&RgbaImage, &RgbaImage),
        edges: usize,
    ) {
        let (changed, max) = compare(plain, smoothed);
        let pixels = plain.pixels().len();
        println!("{name}: {changed} of {pixels} pixels changed, by up to {max}");
        if !has_terrain(smoothed) {
            self.failed
                .push(format!("{name}: no terrain face at the centre"));
        }
        if changed < edges {
            self.failed.push(format!(
                "{name}: no edge was softened ({changed} pixels changed, not {edges})"
            ));
        }
        if changed > pixels / 4 {
            self.failed.push(format!(
                "{name}: {changed} of {pixels} pixels changed, more than edges are"
            ));
        }
    }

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

/// The frame as each way of drawing it leaves it.
struct Frames {
    plain: RgbaImage,
    /// With order-independent transparency.
    oit: RgbaImage,
    /// With FXAA over the world.
    fxaa: RgbaImage,
    /// With the world drawn at four pixels for each one shown.
    ssaa: RgbaImage,
    /// The same with order-independent transparency, whose targets are
    /// then the larger scene's size.
    ssaa_oit: RgbaImage,
    /// With the world's edges drawn at four samples a pixel.
    msaa: RgbaImage,
    /// The same with order-independent transparency, whose stages read
    /// the depth taken to one sample a pixel, and a quad behind the
    /// terrain that tells.
    msaa_oit: RgbaImage,
    /// That frame without multisampling.
    oit_behind: RgbaImage,
    /// With temporal anti-aliasing, a round of its jitter gathered.
    taa: RgbaImage,
    /// The same with order-independent transparency, which reads the
    /// depth buffer too.
    taa_oit: RgbaImage,
}

/// The frame on `P`, then with order-independent transparency, then with
/// each anti-aliasing.
fn draw_both<P: Platform>(window: &Window, validation: bool) -> anyhow::Result<Frames> {
    let how = |oit, aa| How {
        validation,
        oit,
        aa,
        ..How::default()
    };
    Ok(Frames {
        plain: draw::<P>(window, how(false, Method::Off))?,
        oit: draw::<P>(window, how(true, Method::Off))?,
        fxaa: draw::<P>(window, how(false, Method::Fxaa(Quality::High)))?,
        ssaa: draw::<P>(window, how(false, Method::Ssaa(Samples::X4)))?,
        ssaa_oit: draw::<P>(window, how(true, Method::Ssaa(Samples::X4)))?,
        msaa: draw::<P>(window, how(false, Method::Msaa(Samples::X4)))?,
        msaa_oit: draw::<P>(
            window,
            How {
                behind: true,
                ..how(true, Method::Msaa(Samples::X4))
            },
        )?,
        oit_behind: draw::<P>(
            window,
            How {
                behind: true,
                ..how(true, Method::Off)
            },
        )?,
        taa: draw::<P>(window, how(false, Method::Taa(Quality::Medium)))?,
        taa_oit: draw::<P>(window, how(true, Method::Taa(Quality::Medium)))?,
    })
}
