//! The world's 2D layers.

use super::camera::CameraMode;
use super::world_resources::WorldResources;
use super::{DebugFrame, InWorld};
use crate::game::ModHooks;
use crate::render::ActiveRenderer;
use melon_assets::i18n::Lang;
use melon_base::gfx::quad::DrawList;
use melon_gui::hud::debug_entries::Entry;
use melon_gui::hud::item_slot::ItemPainter;
use melon_gui::overlay::{OverlayDraw, OverlayKind, OverlayTextures};
use melon_settings::options::Config;
use melon_settings::options::Toggle;
use miraculix::cast::Cast;
use std::time::Instant;

impl InWorld {
    /// The HUD proper: the effects (unless a screen's panel shows them),
    /// the hotbar and bars, the sidebar, the messages, boss bars and titles.
    fn draw_hud(
        &mut self,
        draw_list: &mut DrawList,
        (assets, painter, lang, config): (&WorldResources, ItemPainter, &Lang, &Config),
        size: (f32, f32),
        effects: bool,
    ) {
        let partial = self.partial_tick();
        if effects {
            melon_gui::hud::effects::draw_hud(
                draw_list,
                &assets.hud.effects,
                &self.status_effects,
                size.0,
            );
        }
        let dots = self.locator_dots();
        let player = melon_gui::hud::HudPlayer {
            inventory: &self.inventory,
            status: &self.status,
            attack: melon_gui::hud::AttackCooldown {
                strength: self.hands.strength.scale(self.attack_delay(), 0.0),
                indicator: config.attack_indicator,
                main_arm: config.main_hand,
                target_ready: self.attack_target_ready(),
            },
            // `Hud.extractCrosshair`: the 3D one stands in for it.
            first_person: self.camera_mode == CameraMode::FirstPerson
                && !self
                    .debug
                    .entries()
                    .is_enabled(melon_gui::hud::debug_entries::Entry::ThreeDimensionalCrosshair),
            dots: dots.as_deref(),
        };
        self.hud.draw(draw_list, &assets.hud, painter, player, size);
        if self.game_mode.current.is_spectator() {
            self.spectator_menu.draw(
                draw_list,
                (&assets.spectator, assets.hud.hotbar_sprites()),
                &|id| assets.players.for_profile(id).texture,
                painter,
                lang,
                size,
            );
        }
        self.hud
            .bosses
            .draw(draw_list, &assets.hud.boss, painter, size, self.hud.ticks());
        self.draw_sleep_overlay(draw_list, painter, size);
        self.draw_sidebar(draw_list, painter, lang, size);
        self.hud
            .draw_overlay_message(draw_list, painter, size, partial);
        self.draw_look(draw_list, assets, painter, size);
        self.hud.draw_title(draw_list, painter, size, partial);
    }

    /// `Hud.extractSleepOverlay`.
    fn draw_sleep_overlay(&self, draw_list: &mut DrawList, painter: ItemPainter, size: (f32, f32)) {
        let amount = self.body.sleep_overlay();
        if amount > 0.0 {
            let alpha = (220.0 * amount).floor() / 255.0;
            let color = [16.0 / 255.0, 16.0 / 255.0, 32.0 / 255.0, alpha];
            draw_list.push_fill(painter.white, 0.0, 0.0, size.0, size.1, color);
        }
    }

    /// The subtitles; hidden, they still show over an open in-game screen.
    fn draw_subtitles(
        &mut self,
        draw_list: &mut DrawList,
        painter: ItemPainter,
        config: &Config,
        size: (f32, f32),
        shown: bool,
    ) {
        if config.toggles.on(Toggle::ShowSubtitles) && (shown || self.overlay.is_some()) {
            let ears = self.listener();
            let listener = melon_gui::hud::subtitles::Listener {
                position: ears.position,
                forward: ears.forward,
                up: ears.up,
            };
            let background = config.chat.world_background_opacity(0.8);
            self.hud.subtitles.draw(
                draw_list,
                painter,
                listener,
                size,
                background,
                Instant::now(),
            );
        } else if !config.toggles.on(Toggle::ShowSubtitles) {
            self.hud.subtitles.clear();
        }
    }

    /// The HUD, the chat and the action bar, and the overlay over them.
    /// Where the blur goes when a module's panel takes the menu's place: the
    /// UI calls before it are blurred.
    pub fn draw_ui(
        &mut self,
        draw_list: &mut DrawList,
        assets: &WorldResources,
        painter: ItemPainter,
        lang: &Lang,
        config: &Config,
        size: (f32, f32),
    ) -> Option<usize> {
        let cooldowns = self.item_cooldowns.clone();
        let painter = ItemPainter {
            cooldowns: Some((&cooldowns, self.partial_tick())),
            ..painter
        };
        // `Hud.isHidden` (F1) leaves the hand pass's overlays, not the camera's.
        let shown = !self.hud_hidden;
        self.effects_frame
            .draw(draw_list, &assets.effects, size, shown);
        let tag_background = config.chat.world_background_opacity(0.25);
        self.draw_text_displays(draw_list, painter, lang, size, tag_background);
        self.draw_name_tags(draw_list, painter, lang, size, tag_background);
        let hide_menu = self.mods_hide_menu();
        let panel = self
            .overlay
            .as_ref()
            .filter(|_| !hide_menu)
            .and_then(|overlay| overlay.effects_panel())
            .filter(|panel| panel.fits(size.0));
        if shown {
            self.draw_hud(
                draw_list,
                (assets, painter, lang, config),
                size,
                panel.is_none(),
            );
        } else {
            self.draw_sleep_overlay(draw_list, painter, size);
        }
        self.draw_subtitles(draw_list, painter, config, size, shown);
        let chat_open = self.overlay_kind() == Some(OverlayKind::Chat);
        if shown || chat_open {
            self.chat
                .draw(draw_list, painter.glyphs(), lang, size.1, chat_open);
        }
        if shown {
            self.draw_tab_list(draw_list, assets, painter, lang, size.0);
        }
        // With mod panels shown, the menu's tooltips wait until they are drawn.
        let deferred = melon_gui::hud::item_slot::DeferredTooltips::default();
        let overlay_painter = ItemPainter {
            deferred: self.mods_shown().then_some(&deferred),
            ..painter
        };
        let carried_at = self.carried_at();
        let mut blur = None;
        if hide_menu {
            // `Screen.extractBackground` in a world: the blur, then the menu background.
            blur = Some(draw_list.seal());
            melon_gui::background::push_menu_overlay(draw_list, painter.white, size.0, size.1);
        } else if let Some(overlay) = &mut self.overlay {
            overlay.draw(&mut OverlayDraw {
                draw_list,
                textures: OverlayTextures {
                    inventory: &assets.inventory,
                    creative: &assets.creative,
                    switcher: &assets.switcher,
                    container: &assets.container,
                    chat: &assets.chat,
                    widgets: &assets.widgets,
                },
                painter: overlay_painter,
                inventory: &self.inventory,
                container: self.menus.open_container.as_ref(),
                chat: &self.chat,
                chat_settings: &config.chat,
                lang,
                size,
                recipes: &self.recipes,
                recipe_sets: &self.recipe_sets,
                ghost: self.menus.ghost_recipe.as_ref(),
                experience_level: self.status.experience_level,
                infinite_materials: self.game_mode.current.has_infinite_materials(),
                entity_preview: self.preview.current,
                carried_at,
            });
        }
        self.draw_mods(draw_list, assets, painter, lang, size);
        for (lines, mouse) in deferred.take() {
            painter.tooltip_lines(draw_list, &lines, mouse, size);
        }
        let effects_tooltip = panel.and_then(|panel| {
            melon_gui::hud::effects::draw_inventory(
                draw_list,
                &assets.hud.effects,
                painter,
                lang,
                &self.status_effects,
                &panel,
                size.0,
            )
            .map(|lines| (lines, panel.mouse))
        });
        if let Some((lines, mouse)) = effects_tooltip {
            painter.tooltip_lines(draw_list, &lines, mouse, size);
        }
        blur
    }

    /// The stacks drawn in the player's hands, each with whether it is in use.
    pub fn held_stacks(
        &self,
    ) -> Vec<(
        &pumpkin_data::item_stack::ItemStack,
        melon_world::item_model::HeldUse,
    )> {
        use melon_world::player::hands::Hand;
        let mut stacks = Vec::with_capacity(4);
        for hand in Hand::ALL {
            let using = self.hands.using_in(hand).is_some();
            let held = self.hand_stack(hand);
            stacks.push((held, self.held_use(hand, held, using)));
            let shown = self.hands.shown(hand);
            stacks.push((shown, self.held_use(hand, shown, using)));
        }
        stacks
    }

    /// Hands the stacks drawn this frame to `visit`, for baking their icons.
    pub fn visit_shown_stacks(
        &self,
        visit: &mut dyn FnMut(&dyn melon_world::item_model::StackKey) -> bool,
    ) {
        let inventory = &self.inventory;
        let mut go = |stack: &melon_world::item_model::KeyedStack| stack.is_empty() || visit(stack);
        let fixed = (0..9)
            .map(|i| inventory.hotbar(i))
            .chain([&inventory.slots()[melon_world::inventory::OFFHAND_SLOT]])
            .all(&mut go);
        if fixed && let Some(menu) = &self.menus.open_container {
            let more = menu
                .slots
                .iter()
                .all(|stack| stack.is_empty() || visit(stack));
            if !more {
                return;
            }
        }
        if fixed && let Some(overlay) = &self.overlay {
            if !overlay.visit_stacks(inventory, visit) {
                return;
            }
            if !self.visit_mod_stacks(visit) {
                return;
            }
        }
        if fixed {
            self.visit_look_stacks(visit);
        }
    }

    /// The F3 overlay, when shown. Its lines are only gathered then.
    pub fn draw_debug(
        &self,
        draw_list: &mut DrawList,
        gui: &melon_gui::assets::GuiAssets,
        renderer: &ActiveRenderer,
        frame: &DebugFrame<'_>,
        (width, height): (f32, f32),
    ) {
        if !self.debug.shown(self.hud_hidden, frame.screen_open) {
            self.debug.forget_columns();
            return;
        }
        let entries = self.debug.entries();
        let lines_of = |entry: Entry, make: &dyn Fn() -> Vec<String>| {
            if entries.is_enabled(entry) {
                make()
            } else {
                Vec::new()
            }
        };
        // `getGpuUtilization`: the GPU's time over the frame's.
        let gpu_ms = renderer.gpu_last_frame().0;
        let gpu_utilization = (gpu_ms > 0.0 && frame.frame_seconds > 0.0)
            .then(|| f64::from(gpu_ms) / (f64::from(frame.frame_seconds) * 1000.0) * 100.0);
        let context = melon_gui::hud::debug::DebugContext {
            entries: &entries,
            fps: self.fps.fps,
            framerate_limit: frame.framerate_limit,
            present_mode: renderer.present_mode_name(),
            refresh_rate: frame.refresh_rate.clone(),
            window: frame.window,
            gpu_utilization,
            position: self.player.pos(),
            yaw_degrees: self.player.yaw(),
            pitch_degrees: self.player.pitch(),
            framebuffer: renderer.framebuffer_size(),
            device: renderer.device_info(),
            dimension: &self.level_info.dimension,
            render: frame.render,
            mesh: self.level.mesh_stats(),
            mesh_memory: renderer.mesh_memory(),
            view_distance: u32::from(frame.config.render_distance),
            simulation_distance: self.level_settings.simulation_distance,
            // Each only when its entry shows: the lines take formatting.
            profile: lines_of(Entry::FrameProfile, &|| {
                self.profiler.summary(renderer.gpu_smoothed())
            }),
            profile_detail: lines_of(Entry::FrameProfileDetail, &|| self.profiler.lines()),
            gpu_profile: lines_of(Entry::GpuPasses, &|| renderer.gpu_profile()),
            subsystems: lines_of(Entry::Subsystems, &|| self.subsystems.lines().to_vec()),
            day: self.clocks.environment(0.0).day,
            day_time: self.clocks.environment(0.0).day_time,
            charts: melon_gui::hud::debug_charts::ChartContext {
                // `TickRateManager.millisecondsPerTick`.
                mspt: 1000.0 / self.level_settings.tick_rate,
                local_server: self.joined.is_integrated(),
                connected: true,
                framerate_limit: frame.framerate_limit,
                profile: self.debug.shown_charts().0.then(|| {
                    let (total, phases) = self.profiler.smoothed();
                    (total, phases.to_vec())
                }),
            },
            extras: {
                let mut extras = self.debug_extras(frame);
                if entries.is_enabled(melon_gui::hud::debug_entries::Entry::PostEffects) {
                    extras.post_effects = renderer.applied_post_effects().to_vec();
                }
                extras
            },
        };
        // `DebugScreenOverlay`'s own scale: only ever smaller than the GUI's.
        let (gui_scale, debug_scale) = (frame.gui_scale, frame.debug_scale);
        let smaller = debug_scale > 0 && debug_scale < gui_scale;
        let size = if smaller {
            let (w, h) = renderer.framebuffer_size();
            (
                (w / debug_scale).nearest_as::<f32>(),
                (h / debug_scale).nearest_as::<f32>(),
            )
        } else {
            (width, height)
        };
        let start = draw_list.vertices_len();
        self.debug.draw(
            draw_list,
            &gui.font,
            &gui.font_textures,
            gui.white,
            &context,
            size,
        );
        if smaller {
            draw_list.scale_since(
                start,
                debug_scale.nearest_as::<f32>() / gui_scale.nearest_as::<f32>(),
            );
        }
    }
}

/// `Minecraft.getFps()`.
pub(super) struct FpsCounter {
    pub(super) frames: u32,
    pub(super) last_second: Instant,
    pub(super) fps: u32,
    /// `Minecraft.lastNanoTime`.
    pub(super) last_frame: Option<Instant>,
}

impl FpsCounter {
    pub(super) fn new() -> Self {
        Self {
            frames: 0,
            last_second: Instant::now(),
            fps: 0,
            last_frame: None,
        }
    }

    /// Counts a frame; the time since the last, in ns.
    pub(super) fn tick(&mut self, now: Instant) -> Option<i64> {
        let since = self
            .last_frame
            .replace(now)
            .map(|last| now.duration_since(last).as_nanos().saturating_as::<i64>());
        self.frames += 1;
        if now.duration_since(self.last_second).as_secs_f32() >= 1.0 {
            self.fps = self.frames;
            self.frames = 0;
            self.last_second = now;
        }
        since
    }
}
