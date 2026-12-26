//! The check of a renderer on Direct3D (`dx12_check`, `dx11_check`): each
//! frame, on the fast paths and on the floor's, against Vulkan's.

use std::marker::PhantomData;
use std::path::Path;

use image::RgbaImage;
use melon_base::gfx::directx::debug_errors;
use melon_base::gfx::switches::{self, Switches};
use melon_render::Platform;
use melon_render_vulkan::VulkanPlatform;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::WindowId;

use crate::chain;
use crate::frame::{How, TOLERANCE, compare, draw, has_terrain, hidden_window};

/// A way to draw the frame: its name, how, and whether with the occlusion
/// culling.
pub(crate) type Way<'a> = (&'static str, How<'a>, bool);

/// Checks `P`, the renderer on `api`, drawing each of `ways`, made from how
/// the frame is drawn and the folder of the post chain.
pub(crate) fn main<P: Platform>(
    api: &'static str,
    ways: for<'a> fn(How<'a>, &'a Path) -> Vec<Way<'a>>,
) {
    let event_loop = EventLoop::new().expect("an event loop");
    let mut check = Check::<P> {
        api,
        ways,
        ran: false,
        failed: Vec::new(),
        platform: PhantomData,
    };
    event_loop.run_app(&mut check).expect("the event loop");
    if check.failed.is_empty() {
        println!("{api}: passed");
    } else {
        for failure in &check.failed {
            println!("FAILED {failure}");
        }
        std::process::exit(1);
    }
}

struct Check<P> {
    api: &'static str,
    ways: for<'a> fn(How<'a>, &'a Path) -> Vec<Way<'a>>,
    ran: bool,
    failed: Vec<String>,
    platform: PhantomData<P>,
}

impl<P: Platform> ApplicationHandler for Check<P> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.ran {
            self.ran = true;
            self.run(event_loop);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

impl<P: Platform> Check<P> {
    fn run(&mut self, event_loop: &ActiveEventLoop) {
        let window = hidden_window(event_loop);
        let assets =
            std::env::temp_dir().join(format!("melon-direct3d-check-{}", std::process::id()));
        chain::write(&assets).expect("a post chain's files");
        let vulkan = |how| match draw::<VulkanPlatform>(&window, how) {
            Ok(image) => Some(image),
            Err(e) => {
                println!("Vulkan: {e:#}; Direct3D compared against nothing");
                None
            }
        };
        let plain = vulkan(How::default());
        let tinted = vulkan(How {
            post: Some(&assets),
            ..How::default()
        });
        if plain.is_some() && plain == tinted {
            self.failed
                .push("the post chain changes nothing".to_owned());
        }
        let how = How {
            validation: true,
            ..How::default()
        };
        for (level, dx_floor) in [("fast", false), ("11_0 alone", true)] {
            for (way, how, occlusion) in (self.ways)(how, &assets) {
                switches::set(Switches {
                    dx_floor,
                    occlusion,
                    ..Switches::from_env()
                });
                // A window's swap chains are all flip-model ones, but only
                // one at a time: each frame gets its own.
                let window = hidden_window(event_loop);
                let reference = if how.post.is_some() { &tinted } else { &plain };
                self.one(&format!("{level}, {way}"), reference.as_ref(), || {
                    draw::<P>(&window, how)
                });
            }
        }
        let _ = std::fs::remove_dir_all(&assets);
        let errors = debug_errors();
        if errors > 0 {
            self.failed
                .push(format!("the debug layer reported {errors} errors"));
        }
    }

    /// `draw`'s frame shows the terrain and reads back as `reference` does.
    fn one(
        &mut self,
        name: &str,
        reference: Option<&RgbaImage>,
        draw: impl FnOnce() -> anyhow::Result<RgbaImage>,
    ) {
        let image = match draw() {
            Ok(image) => image,
            Err(e) => {
                let why = format!("{e:#}");
                if why.contains(&format!("no usable {} GPU", self.api)) {
                    println!("{name}: {why}, skipped");
                } else {
                    self.failed.push(format!("{name}: {why}"));
                }
                return;
            }
        };
        if !has_terrain(&image) {
            self.failed
                .push(format!("{name}: no terrain face at the centre"));
        }
        let Some(reference) = reference else {
            return;
        };
        let (past, max) = compare(reference, &image);
        println!("{name}: {past} pixels past {TOLERANCE}, at most {max} off Vulkan's");
        if past > 0 {
            self.failed.push(format!(
                "{name}: {past} pixels differ from Vulkan's, by up to {max}"
            ));
        }
    }
}
