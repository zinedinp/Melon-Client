//! Reloading every resource when the resource packs change (vanilla
//! `Minecraft.reloadResourcePacks`).

use std::time::Instant;

use super::RunningState;
use super::startup::load_panorama;
use crate::render::{ActiveRenderer, each};
use melon_assets::assets::Assets;
use melon_assets::assets::packs::server::{self, Action};
use melon_assets::assets::packs::{self, repository};
use melon_assets::i18n::Lang;
use melon_gui::assets::GuiAssets;
use melon_gui::screens::menu::connecting::disconnected_screen;
use melon_gui::screens::packs::PackConfirmScreen;
use melon_protocol::component::Component;
use melon_render::{Platform, Renderer};
use melon_settings::options::Config;
use std::fmt::Write as _;

/// `Options.loadSelectedResourcePacks`: forgets the selected packs that are gone or no longer
/// compatible, before the first load.
pub(super) fn load_selected_packs(assets: &Assets, config: &mut Config) {
    let available = repository::available(assets.root(), assets.game_dir());
    repository::load_selected(
        &available,
        &mut config.resource_packs,
        &mut config.incompatible_resource_packs,
    );
}

/// Reads through the packs `config` selects, with the server's on top.
pub(super) fn activate_packs(assets: &Assets, config: &Config) {
    let available = repository::available(assets.root(), assets.game_dir());
    let mut stack = repository::stack(&available, &config.resource_packs, &server::active_packs());
    if cfg!(feature = "mods") {
        stack
            .packs
            .extend(repository::discover_mods(assets.game_dir()));
    }
    if !stack.packs.is_empty() {
        let ids: Vec<&str> = stack.packs.iter().map(|p| p.id.as_str()).collect();
        melon_base::info!("Resource packs: {}", ids.join(", "));
    }
    packs::activate(stack);
    melon_world::resource_cache::clear();
    melon_world::entity::equipment_asset::install(assets.root());
    if cfg!(feature = "mods") {
        melon_world::creative_tabs::apply_from_game_dir(assets.game_dir());
    }
    describe_packs();
}

/// What the active resource packs hold, and which of it Melon has no use for.
fn describe_packs() {
    use melon_assets::assets::packs;
    const USED: &[&str] = &[
        "models",
        "textures",
        "items",
        "blockstates",
        "font",
        "lang",
        "sounds",
        "post_effect",
        "shaders",
        "atlases",
        "particles",
        "texts",
    ];
    use std::collections::{BTreeMap, BTreeSet};

    use melon_core::probe::{enabled, note, section};
    if !enabled() {
        return;
    }
    let stack = packs::active();
    let mut text = String::new();
    if stack.packs.is_empty() {
        return;
    }
    for pack in &stack.packs {
        let _ = write!(text, "### {} ({})\n\n", pack.title, pack.id);
        let inventory = pack.inventory();
        let mut by_namespace: BTreeMap<&str, Vec<(&str, usize)>> = BTreeMap::new();
        for ((namespace, folder), n) in &inventory {
            by_namespace
                .entry(namespace)
                .or_default()
                .push((folder, *n));
        }
        for (namespace, folders) in by_namespace {
            let list: Vec<String> = folders.iter().map(|(f, n)| format!("{f} {n}")).collect();
            let _ = writeln!(text, "- `{namespace}`: {}", list.join(", "));
            for (folder, n) in &folders {
                if !USED.contains(folder) {
                    note("pack.feature", format!("{namespace}/{folder}"), || {
                        format!("{n} files in {}, not read by Melon", pack.id)
                    });
                }
            }
        }
        let mut files = BTreeSet::new();
        pack.list("minecraft", "shaders/core", &mut files);
        for file in &files {
            let name = file.trim_start_matches("shaders/core/");
            let stem = name.split('.').next().unwrap_or(name);
            if !["text", "gui", "position_tex_color", "rendertype_outline"].contains(&stem) {
                note("pack.feature", format!("core shader {name}"), || {
                    format!(
                        "replaces a vanilla world shader in {}; Melon draws the world with its own",
                        pack.id
                    )
                });
            }
        }
        text.push('\n');
    }
    section("Packs", text);
}

/// The active packs' replacements for vanilla's GUI shaders, compiled and handed to the
/// renderer.
pub(super) fn apply_gui_shaders(renderer: &mut ActiveRenderer, assets: &Assets) {
    each!(renderer, r => gui_shaders(r, assets));
}

/// [`apply_gui_shaders`] on `P`.
fn gui_shaders<P: Platform>(renderer: &mut Renderer<P>, assets: &Assets) {
    let shaders = Renderer::<P>::pack_gui_shaders(assets.root());
    for shader in &shaders {
        melon_base::info!("GUI shader from a resource pack: {:?}", shader.program);
    }
    for (program, e) in renderer.set_gui_shaders(&shaders) {
        melon_base::warn!("GUI shader {program:?} unusable: {e:#}");
    }
    match Renderer::<P>::pack_outline_shader(assets.root()) {
        Ok(Some(shader)) => {
            melon_base::info!("World shader from a resource pack: rendertype_outline");
            if let Some(e) = renderer.set_outline_pack_shader(Some(&shader)) {
                melon_base::warn!("World shader rendertype_outline unusable: {e:#}");
            }
        }
        Ok(None) => {
            renderer.set_outline_pack_shader(None);
        }
        Err(e) => {
            melon_base::warn!("World shader rendertype_outline dropped: {e:#}");
            renderer.set_outline_pack_shader(None);
        }
    }
}

/// The post effect chains the packs have (vanilla's entity outline, and any others).
pub(super) fn apply_post_chains(renderer: &mut ActiveRenderer, assets: &Assets) {
    each!(renderer, r => post_chains(r, assets));
}

/// [`apply_post_chains`] on `P`.
fn post_chains<P: Platform>(renderer: &mut Renderer<P>, assets: &Assets) {
    let (chains, blit) = Renderer::<P>::pack_post_chains(assets.root());
    for chain in &chains {
        melon_base::info!("Post effect: {}", chain.id);
    }
    for (id, e) in renderer.set_post_chains(chains, blit.as_ref()) {
        melon_base::warn!("Post effect {id} unusable: {e:#}");
    }
}

impl RunningState {
    /// Builds the pack stack anew and reloads what is read from it.
    pub(super) fn reload_resources(&mut self) {
        let started = Instant::now();
        activate_packs(&self.env.assets, &self.env.config);
        apply_gui_shaders(&mut self.renderer, &self.env.assets);
        apply_post_chains(&mut self.renderer, &self.env.assets);
        let mut ok = true;

        self.renderer
            .begin_texture_reuse(self.env.gui_textures.clone());
        self.renderer.track_textures();
        let gui = GuiAssets::load(&mut self.renderer, &self.env.assets);
        let (textures, _) = self.renderer.take_tracked();
        match gui {
            Ok(gui) => {
                self.renderer.end_texture_reuse(true);
                let active = self.env.gui_assets.pad_glyphs.active.take();
                self.env.gui_assets.pad_glyphs.release(&mut self.renderer);
                self.env.gui_assets = gui;
                self.env.gui_assets.pad_glyphs.active = active;
                self.env.gui_textures = textures;
                // A pack may bring its own glyphs.
                self.load_pad_glyphs();
            }
            Err(e) => {
                melon_base::warn!("GUI textures not reloaded: {e:#}");
                ok = false;
                let mut kept = textures;
                kept.extend(self.renderer.end_texture_reuse(false));
                self.env.gui_textures = kept;
            }
        }

        self.env.lang = Lang::load(&self.env.assets, self.env.config.lang);
        self.screens.refresh_lang(&self.env.lang);
        if let Some(world) = &mut self.world {
            world.refresh_lang(&self.env.lang);
        }
        self.env.audio.reload_sounds(&self.env.assets);

        if let Some(old) = self.background.take() {
            old.release(&mut self.renderer);
        }
        self.background = load_panorama(&mut self.renderer, &self.env.assets);

        if let Some(resources) = self.world_resources.take() {
            if let Some(world) = &mut self.world {
                match resources.reload(&mut self.renderer, &self.env.assets) {
                    Ok(resources) => {
                        world.reload_resources(
                            &mut self.renderer,
                            &resources.colormaps,
                            self.env.config.biome_blend,
                        );
                        self.world_resources = Some(resources);
                    }
                    Err(failed) => {
                        let (old, e) = *failed;
                        melon_base::warn!("World resources not reloaded: {e:#}");
                        ok = false;
                        self.world_resources = Some(old);
                    }
                }
            } else {
                resources.release(&mut self.renderer);
            }
        }

        if self.world_resources.is_none() {
            // Baked ahead again, from the packs active now.
            self.pending_bake = super::PendingBake::start(
                self.env.assets.root().to_path_buf(),
                self.renderer.max_texture_side(),
            );
        }
        if let Some(world) = &mut self.world {
            world.set_chat_settings(&self.env.config.chat, &self.env.gui_assets.font);
        }
        self.resize_gui();
        if !ok {
            // `Minecraft.addResourcePackLoadFailToast`.
            let title = self.env.lang.get("resourcePack.load_fail");
            melon_gui::toast::SystemToast::add_or_update(
                &mut melon_gui::toast::manager(),
                melon_gui::toast::SystemToastId::PackLoadFailure,
                melon_gui::text::StyledText::plain(title),
                None,
            );
        }
        server::reload_finished(ok);
        melon_base::info!("Resources reloaded in {:.2?}", started.elapsed());
    }

    /// Carries out what the server's resource packs need.
    pub(super) fn poll_server_packs(&mut self) {
        let Some(action) = server::poll() else {
            return;
        };
        let ctx = self.env.ctx(self.scale());
        match action {
            Action::Prompt(request) => {
                let screen = PackConfirmScreen::new(&request, &self.env.lang);
                self.screens.push(Box::new(screen), &ctx);
            }
            Action::Reload => self.reload_resources(),
            Action::Disconnect(key) => {
                let reason = Component::translatable(key, Vec::new());
                if self.world.is_some() {
                    self.leave_world(Some(reason.into()));
                } else {
                    server::close_connection();
                    let screen = disconnected_screen("connect.failed", reason.into(), "gui.back");
                    self.screens.replace_top(Box::new(screen), &ctx);
                }
            }
        }
    }

    /// The player answered the server's pack prompt; a saved server remembers the answer.
    pub(super) fn answer_server_packs(&mut self, accept: bool) {
        if let Some((address, policy)) = server::answer_prompt(accept) {
            melon_settings::server_list::set_accept_textures(
                self.env.assets.game_dir(),
                &address,
                policy.accept(),
            );
        }
    }
}
