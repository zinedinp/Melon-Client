//! Draws one fixed 2D frame with [`Renderer2d`] on the API given
//! (`vulkan`, `directx12`, `directx11` or `opengl`) for a few seconds, and prints
//! where the window's inside is on screen, so the two can be compared pixel by pixel.
//!
//! `cargo run -p melon-base --features opengl --example renderer2d -- opengl`

use std::time::{Duration, Instant};

use image::RgbaImage;
use melon_base::gfx::quad::{BlendMode, DrawList};
use melon_base::gfx::{Api, Renderer2d, TextureId};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId, WindowLevel};

struct App {
    api: Api,
    window: Option<Window>,
    renderer: Option<Renderer2d>,
    checker: TextureId,
    started: Instant,
    reported: bool,
}

/// The frame: fills, a sampled texture, a scissor, and every blend mode.
fn frame(white: TextureId, checker: TextureId) -> DrawList {
    let mut ui = DrawList::new();
    ui.push_fill(white, 0.0, 0.0, 160.0, 120.0, [0.2, 0.4, 0.8, 1.0]);
    ui.push_fill(white, 160.0, 120.0, 160.0, 120.0, [0.9, 0.6, 0.1, 1.0]);
    ui.push_sprite(checker, 20.0, 20.0, 64.0, 64.0);
    ui.push_fill(white, 100.0, 60.0, 120.0, 120.0, [1.0, 1.0, 1.0, 0.5]);
    ui.set_scissor(Some([200.0, 10.0, 40.0, 40.0]));
    ui.push_fill(white, 180.0, 0.0, 100.0, 100.0, [0.0, 1.0, 0.0, 1.0]);
    ui.set_scissor(None);
    ui.set_blend(BlendMode::Invert);
    ui.push_fill(white, 250.0, 150.0, 50.0, 50.0, [1.0, 1.0, 1.0, 1.0]);
    ui.set_blend(BlendMode::Additive);
    ui.push_fill(white, 10.0, 180.0, 80.0, 40.0, [0.3, 0.0, 0.0, 1.0]);
    ui.set_blend(BlendMode::Alpha);
    ui.seal();
    ui
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(format!("renderer2d on {}", self.api.name()))
            .with_inner_size(PhysicalSize::new(320, 240))
            .with_resizable(false)
            // On top, so a capture sees it.
            .with_window_level(WindowLevel::AlwaysOnTop);
        let window = event_loop.create_window(attrs).expect("a window");
        let mut renderer = Renderer2d::with_api(&window, self.api, false).expect("a renderer");
        println!(
            "{}: {} ({}), {}",
            self.api.name(),
            renderer.device_info().name,
            renderer.device_info().backend,
            renderer.loader_version()
        );
        let mut checker = RgbaImage::new(2, 2);
        for (x, y, p) in checker.enumerate_pixels_mut() {
            *p = if (x + y) % 2 == 0 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 0, 255])
            };
        }
        self.checker = renderer.load_texture(&checker).expect("a texture");
        self.renderer = Some(renderer);
        self.window = Some(window);
        self.started = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if let WindowEvent::CloseRequested = event {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(window), Some(renderer)) = (&self.window, &mut self.renderer) else {
            return;
        };
        let ui = frame(renderer.white_texture(), self.checker);
        renderer
            .render(&ui, (320.0, 240.0), [0.05, 0.05, 0.05, 1.0])
            .expect("a frame");
        if !self.reported && self.started.elapsed() > Duration::from_millis(800) {
            let at = window.inner_position().expect("a position");
            println!("inside at {} {} 320 240", at.x, at.y);
            self.reported = true;
        }
        if self.started.elapsed() > Duration::from_secs(4) {
            event_loop.exit();
        }
        event_loop.set_control_flow(ControlFlow::Poll);
    }
}

fn main() {
    let api = match std::env::args().nth(1).as_deref() {
        Some("opengl") => Api::OpenGl,
        Some("directx12") => Api::DirectX12,
        Some("directx11") => Api::DirectX11,
        _ => Api::Vulkan,
    };
    let event_loop = EventLoop::new().expect("an event loop");
    let mut app = App {
        api,
        window: None,
        renderer: None,
        checker: TextureId(0),
        started: Instant::now(),
        reported: false,
    };
    event_loop.run_app(&mut app).expect("the event loop");
    // The renderer goes before the window.
    drop(app.renderer.take());
}
