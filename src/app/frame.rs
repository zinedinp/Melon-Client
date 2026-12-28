//! One frame.

use crate::game::ModHooks;
use std::time::{Duration, Instant};

use winit::event_loop::{ActiveEventLoop, ControlFlow};

use super::{RunningState, heartbeat};
use crate::game::world_resources::WorldResources;
use crate::game::{DebugFrame, InWorld};
use crate::render::ActiveRenderer;
use melon_gui::hud::item_slot::ItemPainter;
use melon_gui::widgets::Ui;
use melon_net::join::Left;
use melon_render::{Blur, Frame};
use melon_settings::options::Toggle;
use miraculix::cast::Cast;

impl RunningState {
    pub(super) fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        melon_core::probe::flush_if_due();
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame);
        self.last_frame = now;
        self.watch_ram(now);
        self.heartbeat.frame(now, dt, |line| {
            let (allocated, used) = self.renderer.mesh_memory();
            let vram = self.renderer.vram();
            let pack = self.shader_packs.active_name().unwrap_or("none");
            let in_world = self.world.is_some();
            let ram = numerobis::ram::read();
            heartbeat::describe(line, (allocated, used), vram, ram, (pack, in_world));
        });
        self.env.gui_assets.sync_font(&mut self.renderer);
        // A getter, no query: the swapchain may have been made anew.
        self.env.hdr.output = self.renderer.current_output();
        #[cfg(feature = "hdr")]
        {
            let pattern = self
                .screens
                .top()
                .and_then(melon_gui::screen::Screen::hdr_pattern);
            self.renderer.set_hdr_pattern(pattern);
            let why = self.renderer.dynamic_hdr_error();
            if self.env.hdr.dynamic_hdr_error.as_deref() != why {
                self.env.hdr.dynamic_hdr_error = why.map(str::to_owned);
            }
        }
        if let Some(resources) = &mut self.world_resources {
            crate::game::sync_head_objects(&self.env.gui_assets.font, &mut resources.players);
        }

        self.poll_shader_pack();
        self.poll_asset_repair();
        self.friends_frame();
        if let Some(action) = self.screens.poll() {
            self.apply(action, event_loop);
        }
        let ctx = self.env.ctx(self.scale());
        if let Some(action) = self
            .world
            .as_mut()
            .and_then(|world| world.mods_screen(&ctx))
        {
            self.apply(action, event_loop);
        }
        match self.world.as_mut().and_then(InWorld::take_end) {
            Some(Left::Disconnected(details)) => self.leave_world(Some(details)),
            Some(Left::Transferred(transfer)) => {
                let seen = self.world.as_mut().map(InWorld::take_seen_players);
                self.transfer(transfer, seen.unwrap_or_default());
            }
            None => {}
        }
        self.poll_server_packs();
        self.poll_dialogs();
        self.poll_pads(event_loop);
        self.report_screenshots();
        self.pause_if_inactive();

        if self.world.is_some() {
            if self.draw_world(now, dt.as_secs_f32()) {
                self.finish_bench(event_loop);
                return;
            }
        } else {
            self.draw_menus(dt);
        }
        self.update_music(dt);
        if self.device_lost {
            // Leaving saves a singleplayer world; a renderer on a lost
            // device would only fail again every frame.
            self.leave_world(None);
            event_loop.exit();
            return;
        }
        self.sync_cursor();
        self.sync_cursor_hidden();
        self.sync_ime();
        self.sync_ime_area();
        match self.framerate_limit() {
            None => self.window.request_redraw(),
            Some(fps) => {
                let next = now + Duration::from_secs_f64(1.0 / f64::from(fps));
                self.next_frame = Some(next);
                event_loop.set_control_flow(ControlFlow::WaitUntil(next));
            }
        }
    }

    /// `Screenshot.grab`'s callback: each finished save in the chat
    /// (`showDebugChat`), the file name a link to it.
    fn report_screenshots(&mut self) {
        for saved in self.screenshots.finished() {
            let lang = &self.env.lang;
            let text = match &saved {
                Ok(file) => super::screenshot::saved_message(lang, file),
                Err(e) => {
                    melon_gui::text::StyledText::plain(&lang.format("screenshot.failure", &[e]))
                }
            };
            match &mut self.world {
                Some(world) => world.show_client_message(text, &self.env.gui_assets.font),
                None => match saved {
                    Ok(file) => melon_base::info!("Screenshot: {}", file.display()),
                    Err(e) => melon_base::warn!("Screenshot not saved: {e}"),
                },
            }
        }
    }

    /// The top screen over the panorama, or over the gradient without one.
    fn draw_menus(&mut self, dt: Duration) {
        if let Some(background) = &mut self.background {
            background.tick(dt, self.env.config.panorama_speed);
        }
        let scene = self
            .background
            .as_ref()
            .map(melon_gui::panorama::Panorama::scene);
        if let Some(screen) = self.screens.top_mut() {
            screen.tick();
            let renderer = &mut self.renderer;
            screen.upload_images(&mut |image| renderer.load_texture(image).ok());
        }

        let scale = self.scale();
        let size = scale.virtual_size();
        self.draw_list.clear();
        if scene.is_none() {
            melon_gui::background::push_gradient(
                &mut self.draw_list,
                self.env.gui_assets.white,
                size.0,
                size.1,
            );
        }
        let (shown, list) = (self.screens.shown(), &mut self.draw_list);
        let pad = self.pads.draw(&self.input, None);
        let blur = draw_screens(shown, list, (&self.env, scale), scene.is_some(), None, pad);
        super::toasts::update_and_draw(
            &mut self.draw_list,
            &self.env,
            None,
            size.0,
            (false, false),
        );

        let capture_free = self.capture_for.is_none() && !self.renderer.capture_pending();
        if self.screenshots.begin_frame(capture_free) {
            self.renderer.request_capture();
        }
        let frame = Frame {
            scene: scene.as_ref(),
            ui: &self.draw_list,
            ui_size: scale.projection_size(),
            clear_color: melon_gui::background::CLEAR_COLOR,
            blur,
            pictures: &[],
        };
        let result = self.renderer.render(&frame);
        self.device_lost |= rendered(&result, &mut self.low_memory, &self.window, &self.env.lang);
        collect_captures(
            &mut self.capture_for,
            &mut self.renderer,
            &mut self.screenshots,
            (self.env.assets.game_dir(), self.env.config.hdr.screenshots),
        );
    }

    /// The benchmark is done: its results, the world saved, the game ends.
    fn finish_bench(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(run) = self.bench.take() {
            run.finish();
        }
        if let Some(mut world) = self.world.take() {
            world.release(&mut self.renderer);
            drop(world);
        }
        event_loop.exit();
    }

    /// Draws a frame of the world. Whether the benchmark has finished.
    /// The world's part of a frame before drawing: what the server sent,
    /// the ticks, the sounds, the meshes and icons, then the scene.
    fn update_world(
        &mut self,
        now: Instant,
        dt: f32,
        blocked: bool,
    ) -> Option<(melon_render::SceneFrame, melon_gui::hud::debug::RenderStats)> {
        let scale = self.scale();
        let env = &self.env;
        let world = self.world.as_mut()?;
        world.profiler.begin_at(now);
        let received = world.receive(&mut self.renderer, &env.lang, &env.gui_assets.font);
        self.after_receive(received);
        let env = &self.env;
        let (Some(world), Some(world_resources)) = (&mut self.world, &mut self.world_resources)
        else {
            return None;
        };
        world.profiler.mark("receive");
        let paused = self.game_paused;
        let ticks = world.advance(dt, blocked, paused, &env.world_context(scale));
        play_world_sounds(world, env);
        world_resources.animate(&mut self.renderer, ticks);
        if let Some(screen) = self.screens.top_mut() {
            screen.tick();
            let renderer = &mut self.renderer;
            screen.upload_images(&mut |image| renderer.load_texture(image).ok());
        }
        world.profiler.mark("tick");
        prepare_world(
            world,
            world_resources,
            &mut self.renderer,
            (env, &self.screens),
            scale,
        );
        let aspect = self.renderer.aspect_ratio();
        // The shader pack's programs for this dimension.
        self.renderer.set_pack_dimension(world.dimension());
        // Its block ids in the meshes: new ones mesh the world again.
        world.set_pack_blocks(self.renderer.pack_blocks());
        let (scene, render) = world.scene(
            &mut self.renderer,
            world_resources,
            aspect,
            now,
            &env.config,
            (&env.gui_assets.font, &env.gui_assets.font_textures),
        );
        world.profiler.mark("scene");
        Some((scene, render))
    }

    fn draw_world(&mut self, now: Instant, dt: f32) -> bool {
        self.update_pause();
        self.save_tutorial_step();
        self.first_server_join();
        self.open_world_screens();
        let blocked = self.paused() || self.overlay_open();
        let framerate_limit = self.framerate_limit();
        let Some((scene, render)) = self.update_world(now, dt, blocked) else {
            return false;
        };
        let scale = self.scale();
        let size = scale.virtual_size();
        let env = &self.env;
        let (Some(world), Some(world_resources)) = (&mut self.world, &mut self.world_resources)
        else {
            return false;
        };

        let gui = &env.gui_assets;
        let painter = item_painter(world_resources, gui);
        // One capture at a time: the renderer reads it back frames later.
        let capture_free = self.capture_for.is_none() && !self.renderer.capture_pending();
        let icon_path = if blocked || !capture_free {
            None
        } else {
            self.world_icon.due(world, now, render.sections_drawn)
        };
        self.draw_list.clear();
        let world_blur = world.draw_ui(
            &mut self.draw_list,
            world_resources,
            painter,
            &env.lang,
            &env.config,
            size,
        );
        let refresh_rate = if world.debug_shown() {
            refresh_rate(&self.window, &mut self.refresh_rate)
        } else {
            None
        };
        let debug = DebugFrame {
            render,
            config: &env.config,
            framerate_limit,
            frame_seconds: dt,
            window: window_size(&self.window),
            refresh_rate,
            screen_open: self.screens.top().is_some(),
            gui_scale: scale.scale(),
            debug_scale: debug_scale(env.config.debug_gui_scale, scale, &self.renderer),
        };
        world.draw_debug(&mut self.draw_list, gui, &self.renderer, &debug, size);
        let (shown, list) = (self.screens.shown(), &mut self.draw_list);
        // A screen's blur covers more than a module panel's in place of the menu.
        let pad = self.pads.draw(&self.input, Some(world.pad_scene()));
        let blur = draw_screens(shown, list, (env, scale), true, Some(painter), pad).or(world_blur
            .map(|ui_split| Blur {
                radius: f32::from(env.config.menu_blur),
                ui_split,
            }));
        let hidden = (world.toasts_hidden(), self.screens.in_pause_menu());
        super::toasts::update_and_draw(&mut self.draw_list, env, Some(painter), size.0, hidden);
        world.profiler.mark("ui");
        let probe_shot = request_captures(
            &mut self.renderer,
            (&mut self.draw_list, &mut self.screenshots),
            capture_free,
            icon_path.is_some(),
        );

        let frame = Frame {
            scene: Some(&scene),
            ui: &self.draw_list,
            ui_size: scale.projection_size(),
            clear_color: world.sky_clear_color(),
            blur,
            pictures: world.pictures(),
        };
        let result = self.renderer.render(&frame);
        self.device_lost |= rendered(&result, &mut self.low_memory, &self.window, &self.env.lang);
        world.recycle(scene);
        if let Some(path) = probe_shot {
            self.capture_for = Some(CaptureFor::Probe(path));
        } else if let Some(path) = icon_path {
            self.capture_for = Some(CaptureFor::Icon(path));
        }
        collect_captures(
            &mut self.capture_for,
            &mut self.renderer,
            &mut self.screenshots,
            (self.env.assets.game_dir(), self.env.config.hdr.screenshots),
        );
        mark_render_waits(world, self.renderer.last_waits());
        world.profiler.end();
        match &mut self.bench {
            Some(run) => run.frame(
                world,
                &self.renderer,
                env.audio.stats(),
                dt * 1000.0,
                render,
            ),
            None => false,
        }
    }
}

/// Asks the renderer for this frame's copy: the world icon's (`icon`, the
/// UI left out), else the tester's screenshot, else a player's screenshot.
/// The tester's path, when it is its turn.
fn request_captures(
    renderer: &mut ActiveRenderer,
    (draw_list, screenshots): (
        &mut melon_base::gfx::quad::DrawList,
        &mut super::screenshot::Screenshots,
    ),
    capture_free: bool,
    icon: bool,
) -> Option<std::path::PathBuf> {
    if icon {
        draw_list.clear();
        renderer.request_capture();
    }
    let probe_shot = if capture_free && !icon {
        melon_core::probe::screenshot_due()
    } else {
        None
    };
    if probe_shot.is_some() {
        renderer.request_capture();
    }
    let screenshot_free = capture_free && !icon && probe_shot.is_none();
    if screenshots.begin_frame(screenshot_free) {
        renderer.request_capture();
    }
    probe_shot
}

/// What draws items and their tooltips in the GUI.
fn item_painter<'a>(
    world_resources: &'a WorldResources,
    gui: &'a melon_gui::assets::GuiAssets,
) -> ItemPainter<'a> {
    ItemPainter {
        icons: &world_resources.icons,
        font: &gui.font,
        font_textures: &gui.font_textures,
        white: gui.white,
        tooltip: gui.tooltip,
        deferred: None,
        cooldowns: None,
    }
}

/// The renderer's waits in the profiler's "render".
fn mark_render_waits(world: &mut InWorld, waits: melon_render::FrameWaits) {
    world.profiler.mark_split(
        "render",
        &[
            ("gpu wait", waits.gpu),
            ("acquire wait", waits.acquire),
            ("present", waits.present),
            ("record", waits.record),
            ("record scene", waits.record_scene),
            ("record ui", waits.record_ui),
            ("submit", waits.submit),
            ("gather", waits.gather),
            ("prepare", waits.prepare),
        ],
    );
}

/// The world's sounds this frame: the listener, what plays and stops, the subtitles.
fn play_world_sounds(world: &mut InWorld, env: &super::Env) {
    let ears = world.listener();
    env.audio.set_listener(ears.position, ears.forward, ears.up);
    world.sample_subsystems(env.audio.stats());
    world.set_sound_channels(env.audio.channels_used());
    if world.debug_extended() {
        world.set_sound_cache(env.audio.cache_stats());
    }
    env.audio
        .set_subtitles(env.config.toggles.on(Toggle::ShowSubtitles));
    if world.take_stop_all() {
        env.audio.stop_all();
    }
    world.play_sounds(&env.audio);
    world.hear(env.audio.take_heard(), &env.lang);
}

/// What the frame draws, made ready: the meshes, icons, entities and text displays.
fn prepare_world(
    world: &mut InWorld,
    world_resources: &mut WorldResources,
    renderer: &mut ActiveRenderer,
    (env, screens): (&super::Env, &super::screen_stack::ScreenStack),
    scale: melon_gui::screen::GuiScale,
) {
    world.mesh(renderer, world_resources);
    world.profiler.mark("mesh");
    world_resources.scale_icons(renderer, scale.scale());
    world.prepare_mods(renderer, &env.assets, world_resources);
    world.prepare_look(renderer, &env.assets, world_resources);
    world_resources.prepare_icons(renderer, |visit| {
        world.visit_shown_stacks(visit);
        melon_gui::toast::manager().visit_stacks(visit);
        if let Some(screen) = screens.top() {
            screen.visit_stacks(visit);
        }
    });
    for (stack, using) in world.held_stacks() {
        world_resources.prepare_held(renderer, stack, using);
    }
    world.debug_view.gui_scale = scale.scale().nearest_as::<f32>();
    world.prepare_entities(renderer, world_resources);
    let own = world.profile_id();
    world_resources
        .players
        .request(own, world.profile_textures(own));
    world_resources.players.poll(renderer);
    world.refresh_social(
        &mut world_resources.players,
        &env.config,
        (&env.lang, &env.gui_assets.font),
    );
    world.prepare_entity_preview(renderer, world_resources, &env.config, scale.scale());
    world.profiler.mark("icons");
    {
        let gui = &env.gui_assets;
        let painter = item_painter(world_resources, gui);
        world.prepare_text_displays(renderer, painter, &env.lang);
        world.prepare_signs(renderer, painter, &env.lang);
    }
}

/// The window's size in logical pixels, and its pixel density.
fn window_size(window: &winit::window::Window) -> (u32, u32, f64) {
    let physical = window.inner_size();
    let density = window.scale_factor();
    (
        (f64::from(physical.width) / density)
            .round()
            .saturating_as::<u32>(),
        (f64::from(physical.height) / density)
            .round()
            .saturating_as::<u32>(),
        density,
    )
}

/// F3's GUI scale: `option` (-1: the GUI's, 0: half the automatic one).
fn debug_scale(option: i32, scale: melon_gui::screen::GuiScale, renderer: &ActiveRenderer) -> u32 {
    let (w, h) = renderer.framebuffer_size();
    match option {
        -1 => scale.scale(),
        0 => melon_gui::screen::calculate_scale(0, w, h) / 2,
        n => melon_gui::screen::calculate_scale(n.wrapping_as::<u32>(), w, h),
    }
}

/// F3's refresh rate, asked of the monitor once a second: the OS takes a while to answer.
fn refresh_rate(
    window: &winit::window::Window,
    cached: &mut Option<(Instant, Option<String>)>,
) -> Option<String> {
    let fresh = cached
        .as_ref()
        .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(1));
    if !fresh {
        let label = window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .map(melon_gui::hud::debug::refresh_rate_label);
        *cached = Some((Instant::now(), label));
    }
    cached.as_ref().and_then(|(_, label)| label.clone())
}

/// Reports a frame's outcome; whether the device is lost for good.
fn rendered(
    result: &anyhow::Result<()>,
    low_memory: &mut super::low_memory::LowMemory,
    window: &winit::window::Window,
    lang: &melon_assets::i18n::Lang,
) -> bool {
    let short = result.as_ref().is_err_and(ActiveRenderer::is_out_of_memory);
    low_memory.frame(Instant::now(), short, window, lang);
    result.as_ref().is_err_and(render_failed)
}

/// Reports a frame that failed; whether the device is lost for good.
fn render_failed(e: &anyhow::Error) -> bool {
    if ActiveRenderer::is_device_lost(e) {
        melon_base::warn!(
            "Render error: the GPU lost the device ({e:#}). Melon leaves the world and quits."
        );
        // What to do about it on this OS and GPU; the game then exits with a failure.
        melon_base::diagnose::fatal(e);
        return true;
    }
    melon_base::warn!("Render error, frame skipped: {e:#}");
    false
}

/// The screens shown, bottom first; the blur goes under the topmost one that
/// blurs. Vanilla blurs again for each such screen, Melon once.
fn draw_screens(
    shown: &[Box<dyn melon_gui::screen::Screen>],
    draw_list: &mut melon_base::gfx::quad::DrawList,
    (env, scale): (&super::Env, melon_gui::screen::GuiScale),
    has_background: bool,
    items: Option<ItemPainter>,
    pad: super::pad_menu::PadDraw,
) -> Option<Blur> {
    let targets = pad.pads.menu.begin();
    let blurred = shown
        .iter()
        .rposition(|screen| has_background && screen.blurs_background());
    let mut blur = None;
    for (index, screen) in shown.iter().enumerate() {
        if Some(index) == blurred {
            blur = menu_blur(
                screen.as_ref(),
                draw_list,
                has_background,
                env.config.menu_blur,
            );
        }
        let size = scale.virtual_size();
        let mut ui = Ui::new(draw_list, &env.gui_assets, &env.lang, size);
        if let Some(items) = items {
            ui = ui.with_items(items);
        }
        // A controller steers the top screen only.
        if index + 1 == shown.len() {
            ui = ui.with_targets(&mut *targets);
        }
        screen.draw(&mut ui, &env.ctx(scale));
    }
    pad.pads.menu.finish();
    if pad.leads {
        let held = pad.pads.menu.holds(pad.pads.pointer);
        if let Some(target) = pad.pads.menu.focused(pad.pads.pointer)
            && (held || !target.shows_hover)
        {
            let color = if held { HELD_COLOR } else { [1.0; 4] };
            push_outline(draw_list, env.gui_assets.white, target.rect, color);
        }
        let size = scale.virtual_size();
        let mut ui = Ui::new(draw_list, &env.gui_assets, &env.lang, size);
        if let Some(keyboard) = &pad.pads.keyboard {
            keyboard.keys.draw(&mut ui);
        }
        let closes = shown.last().map(|screen| screen.closes_on_escape());
        if let Some(hints) = pad.hud_hints(closes.is_some(), &env.config.input.pad) {
            melon_gui::widgets::pad_hints::draw_beside_hotbar(&mut ui, &hints.left, &hints.right);
        }
        // An inventory's go to the right as Bedrock's, a menu's to the left as
        // the old console editions'.
        let inventory = closes.is_none() && pad.pads.keyboard.is_none();
        match pad.into_hints(closes, &env.config.input.pad.binds, size) {
            Some(hints) if inventory => {
                melon_gui::widgets::pad_hints::draw_right(&mut ui, &hints);
            }
            Some(hints) => melon_gui::widgets::pad_hints::draw(&mut ui, &hints),
            None => {}
        }
    }
    blur
}

/// The outline of a slider the controller holds, the focus yellow of the old
/// console editions.
const HELD_COLOR: [f32; 4] = [1.0, 1.0, 0.33, 1.0];

/// A line around `rect`: the controller's pointer on a widget that shows no hover
/// of its own (a list's row, a text field), or a slider it holds.
fn push_outline(
    draw_list: &mut melon_base::gfx::quad::DrawList,
    white: melon_base::gfx::TextureId,
    rect: melon_gui::widgets::Rect,
    color: [f32; 4],
) {
    let (x, y, right, bottom) = (rect.x - 1.0, rect.y - 1.0, rect.right(), rect.bottom());
    let (w, h) = (rect.w + 2.0, rect.h + 2.0);
    for edge in [
        [x, y, w, 1.0],
        [x, bottom, w, 1.0],
        [x, y, 1.0, h],
        [right, y, 1.0, h],
    ] {
        draw_list.push_rect(white, edge, [0.0, 0.0, 1.0, 1.0], color);
    }
}

/// The blur behind `screen`, if it has one.
fn menu_blur(
    screen: &dyn melon_gui::screen::Screen,
    draw_list: &mut melon_base::gfx::quad::DrawList,
    has_background: bool,
    radius: u8,
) -> Option<Blur> {
    (has_background && screen.blurs_background()).then(|| Blur {
        radius: f32::from(radius),
        ui_split: draw_list.seal(),
    })
}

/// What a capture on its way back is for, besides a screenshot.
pub(super) enum CaptureFor {
    /// The world's `icon.png`.
    Icon(std::path::PathBuf),
    /// The tester's screenshot.
    Probe(std::path::PathBuf),
}

impl CaptureFor {
    /// Writes `capture` where it belongs, off the render thread.
    fn save(self, capture: melon_render::FrameCapture) {
        let spawned = std::thread::Builder::new()
            .name("capture".to_owned())
            .spawn(move || {
                let Some(image) = capture.into_rgba() else {
                    return;
                };
                match self {
                    Self::Icon(path) => super::world_icon::save(&path, &image),
                    Self::Probe(path) => {
                        if let Err(e) = image.save(&path) {
                            melon_base::warn!("Tester: {} not written: {e}", path.display());
                        }
                    }
                }
            });
        if let Err(e) = spawned {
            melon_base::warn!("capture not written: {e}");
        }
    }
}

/// Hands out a capture that came back from the GPU: to the world icon or
/// the tester (`capture_for`), else to the screenshot waiting for it.
fn collect_captures(
    capture_for: &mut Option<CaptureFor>,
    renderer: &mut crate::render::ActiveRenderer,
    screenshots: &mut super::screenshot::Screenshots,
    (game_dir, files): (&std::path::Path, melon_settings::options::ScreenshotFiles),
) {
    if let Some(owner) = capture_for.take() {
        match renderer.take_capture() {
            Some(capture) => {
                #[cfg(feature = "hdr")]
                drop(renderer.take_capture_hdr());
                owner.save(capture);
            }
            None if renderer.capture_pending() => *capture_for = Some(owner),
            None => {}
        }
    }
    let pending = renderer.capture_pending();
    screenshots.end_frame(game_dir, pending, || {
        super::screenshot::Shot::take(renderer, files)
    });
}
