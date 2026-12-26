//! The renderer on Direct3D 12 in hidden windows: as the client asks for
//! it, then feature level `11_0` alone (the floor switch). Every pipeline
//! is made, the debug layer (where Windows has it installed) reports no
//! error, and a frame of UI quads over a terrain face reads back as
//! Vulkan's does. So it does drawn order-independently, with the face
//! expanded on the GPU from its section, with that culled by occlusion, and
//! through a resource pack's post chain.
//! Without a driver for an API: that part is skipped.

#![cfg(windows)]

#[path = "../../melon-render/tests/frame/mod.rs"]
mod frame;

#[path = "../../melon-render/tests/frame/chain.rs"]
mod chain;

use frame::{How, TOLERANCE, compare, draw, has_terrain, hidden_window};
use image::RgbaImage;
use melon_base::gfx::directx::device::debug_errors;
use melon_base::gfx::switches::{self, Switches};
use melon_render_dx12::DxPlatform;
use melon_render_vulkan::VulkanPlatform;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::window::WindowId;

fn main() {
    let event_loop = EventLoop::new().expect("an event loop");
    let mut check = Check {
        ran: false,
        failed: Vec::new(),
    };
    event_loop.run_app(&mut check).expect("the event loop");
    if check.failed.is_empty() {
        println!("dx12_check: passed");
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
        let window = hidden_window(event_loop);
        let assets = std::env::temp_dir().join(format!("melon-dx12-check-{}", std::process::id()));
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
        let sections = How {
            sections: true,
            ..how
        };
        let ways = [
            ("draws", how, false),
            ("order-independent", How { oit: true, ..how }, false),
            ("expanded sections", sections, false),
            ("culled sections", sections, true),
            (
                "a post chain",
                How {
                    post: Some(&assets),
                    ..how
                },
                false,
            ),
        ];
        for (level, dx_floor) in [("fast", false), ("11_0 alone", true)] {
            for (way, how, occlusion) in ways {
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
                    draw::<DxPlatform>(&window, how)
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
                if why.contains("no usable Direct3D 12 GPU") {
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
