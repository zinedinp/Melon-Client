//! What a joined world draws with, independent of which world.

use melon_world::item_model::HeldUse;
use melon_world::item_model::StackKey;

use super::entity_models::{MobModels, PlayerModels};
use super::held_items::HeldItems;
use crate::render::ActiveRenderer;
use image::RgbaImage;
use melon_assets::assets::Assets;
use melon_base::gfx::TextureId;
use melon_gui::hud::HudTextures;
use melon_gui::hud::item_icon::ItemIcons;
use melon_gui::overlay::container::ContainerTextures;
use melon_gui::overlay::creative::CreativeTextures;
use melon_gui::overlay::game_mode_switcher::SwitcherTextures;
use melon_gui::overlay::inventory::InventoryTextures;
use melon_gui::overlay::spectator_menu::SpectatorTextures;
use melon_render::MeshId;
use melon_world::block_entity;
use melon_world::block_models::{BakedAtlas, BlockModels, ExtraTexture, SpriteSheet};
use melon_world::clouds::CloudTexture;
use melon_world::colormap::ColorMaps;
use melon_world::fluid::FluidSprites;
use melon_world::head_profile::HeadProfile;
use melon_world::texture_animation::TextureAnimator;

pub struct WorldResources {
    /// Every block state's baked model, and the atlas they sample.
    pub models: std::sync::Arc<BlockModels>,
    /// Grass/foliage colour maps, shared with the mesh workers.
    pub colormaps: std::sync::Arc<ColorMaps>,
    pub atlas: TextureId,
    /// The atlas's animated sprites (water, lava, fire...).
    pub animator: TextureAnimator,
    /// Vanilla's `items` atlas, no mipmaps: what held items sample unless
    /// their texture is a block's (see [`melon_world::item_atlas`]).
    pub item_atlas: TextureId,
    pub item_animator: TextureAnimator,
    pub fluids: FluidSprites,
    /// The assets these were loaded from, for what loads on first sight.
    pub root: std::path::PathBuf,
    /// Every particle type's sprites on the block atlas.
    pub particle_sprites: std::sync::Arc<melon_world::particle::animation::SpriteSets>,
    /// The player models (Steve's wide arms, Alex's slim ones) and the skins.
    pub players: PlayerModels,
    /// The mob models and the mob and armor textures seen so far.
    pub mobs: MobModels,
    pub hud: HudTextures,
    pub effects: melon_gui::effects::EffectTextures,
    pub inventory: InventoryTextures,
    pub creative: CreativeTextures,
    pub switcher: SwitcherTextures,
    pub chat: melon_gui::overlay::chat::sprites::ChatTextures,
    pub widgets: melon_gui::overlay::widgets::WidgetTextures,
    pub container: ContainerTextures,
    /// What the recipe categories draw.
    /// The sprites and textures client mods' panels name, loaded on first use.
    #[cfg(feature = "mods")]
    pub mod_textures: melon_mods::PanelTextures,
    /// The sprites the look panel's `icon` elements name, loaded on first use.
    pub look_icons: melon_gui::hud::look::LookIcons,
    pub spectator: SpectatorTextures,
    /// The tab list's ping bars.
    pub tab: melon_gui::hud::player_tab::TabTextures,
    pub icons: ItemIcons,
    pub held: HeldItems,
    /// Blocks mobs carry (an enderman's).
    pub blocks: super::block_meshes::BlockMeshes,
    pub sky: SkyResources,
    pub weather: WeatherResources,
    pub glint: GlintTextures,
    pub shadow: TextureId,
    /// `textures/misc/forcefield.png`, the world border's wall, repeating.
    pub forcefield: TextureId,
    /// `destroy_stage_0` to `_9`: the cracks of a block being broken.
    pub destroy_stages: [TextureId; 10],
    /// What [`Self::load`] uploaded, freed or reused by a reload.
    textures: Vec<TextureId>,
    meshes: Vec<MeshId>,
}

/// What [`WorldResources`] reads without the GPU: every block state's
/// baked model, both atlases' pixels, the particle sprites and the colour
/// maps.
pub struct Baked {
    models: BlockModels,
    atlas: BakedAtlas,
    items: SpriteSheet,
    particle_sprites: melon_world::particle::animation::SpriteSets,
    fluids: FluidSprites,
    colormaps: ColorMaps,
}

impl Baked {
    /// From the active packs over `assets_root`, atlases at most `max_side` wide.
    #[must_use]
    pub fn new(assets_root: &std::path::Path, max_side: u32) -> Self {
        let mut extras: Vec<ExtraTexture> = FluidSprites::TEXTURES
            .iter()
            .map(|id| ExtraTexture {
                id: (*id).to_owned(),
                image: None,
            })
            .collect();
        extras.extend(block_entity::atlas_textures(assets_root));
        extras.extend(
            melon_world::particle::animation::SpriteSets::texture_ids(assets_root)
                .into_iter()
                .map(|id| ExtraTexture { id, image: None }),
        );
        let (models, atlas) = BlockModels::bake(assets_root, extras, max_side);
        let sprite = |id: &str| models.sprite(id).unwrap_or([0.0; 4]);
        let fluids = FluidSprites {
            water_still: sprite(FluidSprites::TEXTURES[0]),
            water_flow: sprite(FluidSprites::TEXTURES[1]),
            water_overlay: sprite(FluidSprites::TEXTURES[2]),
            lava_still: sprite(FluidSprites::TEXTURES[3]),
            lava_flow: sprite(FluidSprites::TEXTURES[4]),
        };
        let particle_sprites = melon_world::particle::animation::SpriteSets::load(
            assets_root,
            |id| models.sprite(id),
            sprite("minecraft:particle/generic_0"),
        );
        let items = melon_world::block_models::pack_sprites(
            assets_root,
            melon_world::item_atlas::texture_ids(assets_root),
            max_side,
        );
        Self {
            models,
            atlas,
            items,
            particle_sprites,
            fluids,
            colormaps: ColorMaps::load(assets_root),
        }
    }
}

/// A [`Baked`] made on a thread of its own, started with the menu, so
/// that joining a world only uploads it.
pub struct PendingBake(std::thread::JoinHandle<Baked>);

impl PendingBake {
    /// Starts it from the packs active now; `None` without a thread.
    pub fn start(assets_root: std::path::PathBuf, max_side: u32) -> Option<Self> {
        let started = std::thread::Builder::new()
            .name("bake".to_owned())
            .spawn(move || {
                melon_base::platform::lower_thread_priority();
                Baked::new(&assets_root, max_side)
            });
        match started {
            Ok(thread) => Some(Self(thread)),
            Err(e) => {
                melon_base::warn!("Block models not baked ahead: {e}");
                None
            }
        }
    }

    /// Waits for it; `None` if it panicked, to be baked again in place.
    #[must_use]
    pub fn finish(self) -> Option<Baked> {
        self.0.join().ok()
    }
}

/// `environment/celestial/moon/*`, by moon phase.
const MOON_PHASES: [&str; 8] = [
    "full_moon",
    "waning_gibbous",
    "third_quarter",
    "waning_crescent",
    "new_moon",
    "waxing_crescent",
    "first_quarter",
    "waxing_gibbous",
];

/// The sky's textures and meshes, for `InWorld::sky_draws`.
pub struct SkyResources {
    pub sun: TextureId,
    /// By moon phase, the full moon first.
    pub moon: [TextureId; 8],
    pub end_sky: TextureId,
    pub sun_mesh: MeshId,
    pub moon_mesh: MeshId,
    pub star_mesh: MeshId,
    /// The sky's disc, and the dark one below the horizon.
    pub disc_mesh: MeshId,
    pub dark_disc_mesh: MeshId,
    /// [`melon_world::sky::horizon`]: a shader pack's sky below the disc.
    pub horizon_mesh: MeshId,
    /// The dusk glow's fan.
    pub sunrise_mesh: MeshId,
    pub end_sky_mesh: MeshId,
}

impl SkyResources {
    fn load(renderer: &mut ActiveRenderer, assets: &Assets) -> anyhow::Result<Self> {
        use melon_world::sky;
        let mut moon = [TextureId(0); 8];
        for (texture, phase) in moon.iter_mut().zip(MOON_PHASES) {
            let id = format!("minecraft:environment/celestial/moon/{phase}.png");
            *texture = renderer.asset_texture(assets, &id)?;
        }
        Ok(Self {
            sun: renderer.asset_texture(assets, "minecraft:environment/celestial/sun.png")?,
            moon,
            end_sky: renderer.asset_texture(assets, "minecraft:environment/end_sky.png")?,
            sun_mesh: renderer.upload_mesh(&sky::sun_quad())?,
            moon_mesh: renderer.upload_mesh(&sky::moon_quad())?,
            star_mesh: renderer.upload_mesh(&sky::star_quads())?,
            disc_mesh: renderer.upload_mesh(&sky::sky_disc(16.0))?,
            dark_disc_mesh: renderer.upload_mesh(&sky::sky_disc(-16.0))?,
            // Near enough for any far plane.
            horizon_mesh: renderer.upload_mesh(&sky::horizon(64.0))?,
            sunrise_mesh: renderer.upload_mesh(&sky::sunrise_fan())?,
            end_sky_mesh: renderer.upload_mesh(&sky::end_sky_box())?,
        })
    }
}

/// Clouds, rain and snow, for `InWorld::atmosphere_draws`.
pub struct WeatherResources {
    /// Packed `clouds.png` cells, CPU-side.
    pub clouds: CloudTexture,
    /// `textures/environment/rain.png`, repeating.
    pub rain: TextureId,
    /// `textures/environment/snow.png`, repeating.
    pub snow: TextureId,
    /// Their drop streaks, for `weather.vert` (`world::weather::template`).
    pub rain_template: MeshId,
    pub snow_template: MeshId,
}

impl WeatherResources {
    fn load(renderer: &mut ActiveRenderer, assets: &Assets) -> anyhow::Result<Self> {
        let rain = assets.image("minecraft:environment/rain.png")?;
        let snow = assets.image("minecraft:environment/snow.png")?;
        Ok(Self {
            clouds: CloudTexture::load(assets.root()),
            rain: renderer.load_texture_tiled(&rain)?,
            snow: renderer.load_texture_tiled(&snow)?,
            rain_template: upload_template(renderer, &rain)?,
            snow_template: upload_template(renderer, &snow)?,
        })
    }
}

/// `textures/misc/enchanted_glint_{item,armor}.png`.
pub struct GlintTextures {
    pub item: TextureId,
    /// The item glint's pixels, for the GUI's own copy.
    pub item_image: RgbaImage,
    pub armor: TextureId,
    /// The armor glint's pixels, for the entity previews drawn on the CPU.
    pub armor_image: RgbaImage,
}

impl GlintTextures {
    fn load(renderer: &mut ActiveRenderer, assets: &Assets) -> anyhow::Result<Self> {
        let item = assets.image("minecraft:misc/enchanted_glint_item.png")?;
        let armor_image = assets.image("minecraft:misc/enchanted_glint_armor.png")?;
        Ok(Self {
            item: renderer.load_texture_linear_tiled(&item)?,
            item_image: item,
            armor: renderer.load_texture_linear_tiled(&armor_image)?,
            armor_image,
        })
    }
}

impl WorldResources {
    /// Uploads `baked`, or what it would hold, baked now.
    ///
    /// # Errors
    ///
    /// When a texture or mesh can't be uploaded.
    pub fn load(
        renderer: &mut ActiveRenderer,
        assets: &Assets,
        baked: Option<Baked>,
    ) -> anyhow::Result<Self> {
        renderer.track_textures();
        let result = Self::build(renderer, assets, baked);
        let (textures, meshes) = renderer.take_tracked();
        match result {
            Ok(mut loaded) => {
                loaded.textures = textures;
                loaded.meshes = meshes;
                renderer.bind_gui_glint(&loaded.glint.item_image);
                Ok(loaded)
            }
            Err(e) => {
                for t in textures {
                    renderer.free_texture(t);
                }
                for m in meshes {
                    renderer.free_mesh(m);
                }
                Err(e)
            }
        }
    }

    /// Loads everything again from the current resource packs.
    ///
    /// # Errors
    ///
    /// When a texture or mesh can't be uploaded.
    pub fn reload(
        mut self,
        renderer: &mut ActiveRenderer,
        assets: &Assets,
    ) -> Result<Self, Box<(Self, anyhow::Error)>> {
        renderer.begin_texture_reuse(self.textures.clone());
        renderer.track_textures();
        let result = Self::build(renderer, assets, None);
        let (textures, meshes) = renderer.take_tracked();
        match result {
            Ok(mut loaded) => {
                renderer.end_texture_reuse(true);
                loaded.textures = textures;
                loaded.meshes = meshes;
                loaded.players.adopt_fetched(&mut self.players);
                self.textures.clear();
                self.release(renderer);
                renderer.bind_gui_glint(&loaded.glint.item_image);
                Ok(loaded)
            }
            Err(e) => {
                renderer.end_texture_reuse(false);
                for m in meshes {
                    renderer.free_mesh(m);
                }
                Err(Box::new((self, e)))
            }
        }
    }

    /// Frees every texture and mesh, then lets the renderer merge the
    /// texture descriptor pools that overflowed meanwhile (many custom
    /// held items) back into one. A reload ends here too, with the new
    /// textures already in place.
    pub fn release(mut self, renderer: &mut ActiveRenderer) {
        self.icons.release(renderer);
        self.held.release(renderer);
        self.blocks.release(renderer);
        self.players.release_fetched(renderer);
        self.mobs.release(renderer);
        for texture in self.textures.drain(..) {
            renderer.free_texture(texture);
        }
        for mesh in self.meshes.drain(..) {
            renderer.free_mesh(mesh);
        }
    }

    fn build(
        renderer: &mut ActiveRenderer,
        assets: &Assets,
        baked: Option<Baked>,
    ) -> anyhow::Result<Self> {
        let players = PlayerModels::load(renderer, assets)?;
        let mobs = MobModels::load(renderer, assets)?;
        let Baked {
            models,
            atlas,
            items,
            particle_sprites,
            fluids,
            colormaps,
        } = baked.unwrap_or_else(|| Baked::new(assets.root(), renderer.max_texture_side()));
        renderer.set_quad_table(models.quad_corners())?;
        renderer.set_fluid_sprites(&fluids)?;
        let models = std::sync::Arc::new(models);
        let block_atlas = renderer.load_texture_mipmapped(&atlas.image, &atlas.mips)?;
        let item_atlas = renderer.load_texture(&items.image)?;
        let item_sprites = std::sync::Arc::new(items.sprites);
        let item_sheet = melon_gui::hud::item_icon::ItemSheet {
            texture: item_atlas,
            sprites: item_sprites.clone(),
        };
        let sheets = super::held_items::Sheets {
            items: item_atlas,
            item_sprites,
            blocks: block_atlas,
            models: models.clone(),
            item_side: items.image.width(),
            block_side: atlas.image.width(),
        };
        Ok(Self {
            fluids,
            particle_sprites: std::sync::Arc::new(particle_sprites),
            root: assets.root().to_path_buf(),
            animator: atlas.animator,
            atlas: block_atlas,
            item_atlas,
            item_animator: items.animator,
            models,
            colormaps: std::sync::Arc::new(colormaps),
            players,
            mobs,
            hud: HudTextures::load(renderer, assets)?,
            effects: melon_gui::effects::EffectTextures::load(renderer, assets)?,
            inventory: InventoryTextures::load(renderer, assets)?,
            creative: CreativeTextures::load(renderer, assets)?,
            switcher: SwitcherTextures::load(renderer, assets)?,
            chat: melon_gui::overlay::chat::sprites::ChatTextures::load(renderer, assets)?,
            widgets: melon_gui::overlay::widgets::WidgetTextures::load(renderer, assets)?,
            container: ContainerTextures::load(renderer, assets)?,
            #[cfg(feature = "mods")]
            mod_textures: melon_mods::PanelTextures::default(),
            look_icons: melon_gui::hud::look::LookIcons::default(),
            spectator: SpectatorTextures::load(renderer, assets)?,
            tab: melon_gui::hud::player_tab::TabTextures::load(renderer, assets)?,
            icons: ItemIcons::new(assets.root(), item_sheet, renderer.max_texture_side()),
            held: HeldItems::new(assets.root(), sheets),
            blocks: super::block_meshes::BlockMeshes::default(),
            sky: SkyResources::load(renderer, assets)?,
            weather: WeatherResources::load(renderer, assets)?,
            glint: GlintTextures::load(renderer, assets)?,
            shadow: renderer.asset_texture(assets, "minecraft:misc/shadow.png")?,
            forcefield: renderer
                .load_texture_tiled(&assets.image("minecraft:misc/forcefield.png")?)?,
            destroy_stages: {
                let mut stages = [TextureId(0); 10];
                for (i, stage) in stages.iter_mut().enumerate() {
                    let id = format!("minecraft:block/destroy_stage_{i}.png");
                    *stage = renderer.asset_texture(assets, &id)?;
                }
                stages
            },
            textures: Vec::new(),
            meshes: Vec::new(),
        })
    }

    /// The nether portal's sprite in the block atlas.
    pub fn nether_portal_sprite(&self) -> Option<melon_gui::effects::AtlasSprite> {
        self.models
            .sprite("minecraft:block/nether_portal")
            .map(|uv| melon_gui::effects::AtlasSprite {
                atlas: self.atlas,
                uv,
            })
    }

    /// Runs `ticks` client ticks of the atlas animations and uploads the changed frames.
    pub fn animate(&mut self, renderer: &mut ActiveRenderer, ticks: u32) {
        for (x, y, levels) in self.animator.advance(ticks) {
            for (level, image) in (0..).zip(levels) {
                renderer.update_texture(self.atlas, level, x >> level, y >> level, image);
            }
        }
        for (x, y, levels) in self.item_animator.advance(ticks) {
            if let Some(image) = levels.into_iter().next() {
                renderer.update_texture(self.item_atlas, 0, x, y, image);
            }
        }
    }

    /// Makes sure `stack` can be drawn in hand.
    pub fn prepare_held(
        &mut self,
        renderer: &mut ActiveRenderer,
        stack: &impl StackKey,
        using: impl Into<HeldUse>,
    ) {
        let using = using.into();
        self.held.prepare(renderer, stack, using);
        if !stack.has_head() {
            return;
        }
        let stack = stack.stack();
        if let Some(profile) = HeadProfile::of_stack(stack) {
            self.players.request_head(&profile);
            let own = self.players.has_head_skin(&profile);
            let skin = self.players.for_head(Some(&profile)).image;
            self.held.prepare_head(
                renderer,
                stack,
                &profile,
                (skin, own),
                using == HeldUse::Using,
            );
        }
    }

    /// Fits the icons to `gui_scale`, the ones menus show first made ahead.
    pub fn scale_icons(&mut self, renderer: &mut ActiveRenderer, gui_scale: u32) {
        if self.icons.set_gui_scale(renderer, gui_scale) {
            self.icons.warm(creative_stacks);
        }
    }

    /// Bakes the icons of the stacks about to be drawn.
    pub fn prepare_icons(
        &mut self,
        renderer: &mut ActiveRenderer,
        stacks: impl FnOnce(&mut dyn FnMut(&dyn StackKey) -> bool),
    ) {
        let mut heads = Vec::new();
        self.icons.prepare_batch(renderer, |visit| {
            stacks(&mut |stack| {
                visit(stack);
                if stack.has_head() {
                    heads.push(stack.stack().clone());
                }
                true
            });
        });
        for stack in heads {
            let Some(profile) = HeadProfile::of_stack(&stack) else {
                continue;
            };
            self.players.request_head(&profile);
            let own = self.players.has_head_skin(&profile);
            let skin = self.players.for_head(Some(&profile)).image;
            self.icons
                .prepare_head(renderer, &stack, &profile, skin, own);
        }
    }
}

/// Every creative tab's icon and the search tab's items: what menus show
/// first, made ahead so the first open does not wait for them.
fn creative_stacks() -> Vec<pumpkin_data::item_stack::ItemStack> {
    let tabs = melon_world::creative_tabs::tabs();
    let icons = tabs.iter().map(|tab| tab.icon.clone());
    let search = tabs
        .iter()
        .filter(|tab| tab.kind == melon_world::creative_tabs::TabType::Search)
        .flat_map(|tab| tab.items.iter().cloned());
    icons.chain(search).collect()
}

/// A weather texture's drop streaks as the template `weather.vert` places.
fn upload_template(
    renderer: &mut ActiveRenderer,
    image: &image::RgbaImage,
) -> anyhow::Result<MeshId> {
    use melon_world::weather;
    let (width, height) = image.dimensions();
    renderer.upload_mesh(&weather::template(&weather::streaks(image), width, height))
}
