//! Contract between the three layers, and a frame's flow on the GPU
//! ([`submit`]) and its captures.
//!
//! A frame's stages, in [`submit`]: prepare (allocations, before the
//! image is acquired), uploads with the terrain's expansion and culling,
//! the world ([`world`]: the stage a shader pack replaces), the UI and
//! menu blur, the HDR output and captures.

pub(crate) mod capture;
pub(crate) mod freeze;
pub(crate) mod submit;
pub(crate) mod world;

use glam::Mat4;
use numerobis::elem::Pod;

use crate::{CubeMapId, IndexMeshId, LineMeshId, MeshId, ParticleMeshId, QuadMeshId};
use melon_base::gfx::TextureId;
use melon_base::gfx::quad::DrawList;
use melon_core::bits::Bits;
use melon_world::mesh::WorldVertex;
use miraculix::cast::Cast;

/// One frame: scene first, then UI on top.
pub struct Frame<'a> {
    /// World. `None`: no 3D background, only [`Frame::clear_color`].
    pub scene: Option<&'a SceneFrame>,
    pub ui: &'a DrawList,
    /// The GUI pixels the window spans (`GuiScale::projection_size`): the
    /// `ui` vertices are drawn over this, whole window pixels per GUI pixel.
    pub ui_size: (f32, f32),
    pub clear_color: [f32; 4],
    /// Blur what was drawn before a point in the UI list, then draw the rest over it.
    pub blur: Option<Blur>,
    /// Drawn before everything else, into their own textures, which `ui`
    /// shows.
    pub pictures: &'a [crate::PictureDraw],
}

/// `Screen.extractBlurredBackground`: the frame so far, blurred, under a menu.
#[derive(Clone, Copy)]
pub struct Blur {
    /// The box width in pixels (`Options.menuBackgroundBlurriness`).
    pub radius: f32,
    /// The scene and the UI calls before this index are blurred.
    pub ui_split: usize,
}

/// World snapshot for one frame.
pub struct SceneFrame {
    pub sky: Option<Sky>,
    pub world: Option<WorldDraw>,
    /// Extra meshes drawn with the same camera as `world` (terrain).
    pub entities: Vec<EntityDraw>,
    /// Drawn in [`RenderLayer::Particles`], cut out ones first.
    pub particles: Vec<ParticleDraw>,
    /// Cloud boxes, camera-relative, white texture, vertex colour.
    pub clouds: Option<CloudDraw>,
    /// Rain then snow columns, camera-relative, wrapping environment textures.
    pub weather: Vec<WeatherDraw>,
    /// The block outline and the debug gizmos' lines.
    pub lines: Vec<LineDraw>,
    /// `textures/misc/enchanted_glint_{item,armor}.png`, for the overlay.
    pub glint_item: Option<TextureId>,
    pub glint_armor: Option<TextureId>,
    /// The entities (indices into [`Self::entities`]) that glow, with their colour.
    pub glowing: Vec<(usize, [u8; 3])>,
    /// Post effect chains the scene asks for (`creeper`, `invert`...), by id.
    pub post_effects: Vec<String>,
    /// What a shader pack's shadow pass draws of the terrain
    /// ([`crate::Renderer::pack_shadow_culling`]); `None` without one.
    pub shadow: Option<ShadowDraw>,
    /// `Options.improvedFog`, and whether `improvedTransparency` brings the
    /// clouds into it.
    pub improved_fog: ImprovedFog,
    /// The translucent terrain, the blended particles and the weather drawn
    /// order-independently (`pass::oit`, vanilla's under
    /// `Options.improvedTransparency`), where the device can.
    pub oit: bool,
}

/// What the terrain's fog fades into (vanilla 26.4 `terrain.fsh`): the
/// fog's colour, or the sky drawn behind it into a target of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImprovedFog {
    /// `Options.improvedFog` off: the fog's colour.
    #[default]
    Off,
    /// The sky (`IMPROVED_FOG`).
    Sky,
    /// The sky and the clouds behind the terrain (`CLOUDS_IN_FOG`, with
    /// `Options.improvedTransparency`).
    SkyAndClouds,
}

impl ImprovedFog {
    /// The mode `Options.improvedFog` and `improvedTransparency` give.
    #[must_use]
    pub const fn of(improved_fog: bool, improved_transparency: bool) -> Self {
        match (improved_fog, improved_transparency) {
            (false, _) => Self::Off,
            (true, false) => Self::Sky,
            (true, true) => Self::SkyAndClouds,
        }
    }
}

/// How a shader pack's shadow camera culls
/// ([`crate::Renderer::pack_shadow_culling`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowCulling {
    /// Player space to Vulkan's clip space (depth `0..1`), as
    /// `melon_world::culling::frustum::Frustum` takes it.
    pub view_proj: Mat4,
    /// How far from the eye it draws each way (`shadowDistanceRenderMul`);
    /// `None`: as far as the render distance.
    pub reach: Option<f32>,
    /// Whether its frustum culls (`shadow.culling`); off, only the reach.
    pub frustum: bool,
    /// `shadow.culling=reversed`: the cube this far around the eye
    /// (`voxelDistance`) is drawn whole, past the frustum.
    pub keep: Option<f32>,
}

/// The terrain in the shadow camera's view: every face of its sections,
/// one draw per run (the GPU's expansion is the camera's), as
/// [`WorldDraw`]'s lists.
#[derive(Default)]
pub struct ShadowDraw {
    pub chunks: Vec<ChunkDraw>,
    pub cutout: Vec<ChunkDraw>,
    pub translucent: Vec<ChunkDraw>,
    /// The entities only the shadow camera sees (the camera culled them),
    /// drawn in the shadow pass alone.
    pub entities: Vec<EntityDraw>,
}

/// Rain or snow: the texture's drop streaks (`template`, static) drawn once
/// per piece of a column in `pieces` (`world::weather::{template, pieces}`).
#[derive(Clone, Copy)]
pub struct WeatherDraw {
    pub template: MeshId,
    pub pieces: MeshId,
    /// Whether the template's second half, the wrapped copies, is drawn.
    pub wraps: bool,
    pub atlas: TextureId,
    pub model: Mat4,
    pub origin: glam::IVec3,
}

/// The cloud mesh and the colour it is drawn in this frame. The mesh holds
/// each cell's colour and face shade only, so it outlives the time of day
/// and the weather, which only change `color` (vanilla `CloudColor`).
pub struct CloudDraw {
    pub draw: EntityDraw,
    /// Multiplied onto the vertex colours, alpha included.
    pub color: [f32; 4],
}

/// [`LineSegment`](melon_world::mesh::LineSegment)s: the block outline or
/// the debug gizmos.
#[derive(Clone)]
pub struct LineDraw {
    pub mesh: LineMeshId,
    /// From the mesh to world space less [`Self::origin`].
    pub model: Mat4,
    /// The block `model` is relative to.
    pub origin: glam::IVec3,
    pub style: LineStyle,
}

/// Which of vanilla's line pipelines a [`LineDraw`] takes, and when it is
/// drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStyle {
    /// `RenderPipelines.LINES`: depth written, not blended. With the solid
    /// entities (the opaque gizmos, the high contrast outline's black).
    Opaque,
    /// `LINES_DEPTH_BIAS`: the same, a little nearer, so it wins over an
    /// [`Self::Opaque`] line it lies on (the high contrast outline).
    OpaqueDepthBias,
    /// `LINES_TRANSLUCENT`: blended, depth written. After the blob shadows,
    /// before the translucent terrain (the block outline).
    Translucent,
    /// The same after the translucent terrain: the outline of a block that
    /// is drawn in it (`BlockOutlineRenderState.isTranslucent`).
    TranslucentAfterTerrain,
    /// `LINES_TRANSLUCENT_NO_DEPTH_WRITE`: blended, depth left alone. After
    /// the blob shadows (the see-through gizmos).
    TranslucentNoDepthWrite,
    /// `LINES` in `render3dHud`: after the hand, on the depth cleared for
    /// it, so no block covers it (the F3 crosshair).
    Hud,
}

/// One non-terrain mesh in world space: `model` places [`EntityDraw::mesh`].
#[derive(Clone)]
pub struct EntityDraw {
    pub mesh: MeshId,
    pub atlas: TextureId,
    /// From the mesh to world space less [`Self::origin`].
    pub model: Mat4,
    /// The block `model` is relative to.
    pub origin: glam::IVec3,
    /// [`RenderLayer::Entities`] or [`RenderLayer::Hand`].
    pub layer: RenderLayer,
    pub blend: Blending,
    /// The light on this draw (`EntityRenderer.getPackedLightCoords` at the entity).
    pub light: Option<[f32; 3]>,
    /// Hurt red or creeper white, see `DrawLight::overlay`.
    pub overlay: f32,
    /// Enchantment glint overlay (`ItemStack.hasFoil`).
    pub glint: Glint,
    /// Multiplies the texels' alpha: a model drawn with a colour whose
    /// alpha is below one (a shulker bullet's glow, an experience orb).
    pub alpha: f32,
    /// `OffsetTextureTransform`; additive draws are energy swirls.
    pub scroll: Option<[f32; 2]>,
    /// What a shader pack knows it as.
    pub pack: PackId,
    /// The item it draws (`torch`; empty for none), for a shader pack's
    /// `currentRenderedItemId`.
    pub item: &'static str,
}

/// What a shader pack knows a draw as: an entity of a type (its
/// `entity.properties` id is `entityId`), or block entities (each
/// vertex's block id is its `blockEntityId`; they draw through
/// `gbuffers_block`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PackId {
    #[default]
    None,
    /// The type's registry name (`zombie`), and the block and sky light
    /// levels at it (`0..15`): the `UV2` a pack reads where vanilla
    /// draws the colour they give.
    Entity {
        kind: &'static str,
        light: [u8; 2],
        /// The player's own body: alone in a shadow pass with only
        /// `shadowPlayer` on, as Iris draws it.
        own: bool,
    },
    /// No entity the pack names (the first-person hand and what it holds),
    /// lit at these block and sky levels.
    Lit([u8; 2]),
    BlockEntities,
    /// One block entity drawn as a model (a placed player head): through
    /// `gbuffers_block` and the shadow pass's `shadowBlockEntities`, its
    /// block state's id `blockEntityId`, lit at these block and sky levels.
    Block {
        state: u16,
        light: [u8; 2],
    },
}

impl PackId {
    /// Whether it draws through `gbuffers_block`.
    #[must_use]
    pub const fn block_entity(self) -> bool {
        matches!(self, Self::BlockEntities | Self::Block { .. })
    }
}

/// How an [`EntityDraw`] meets what is drawn already. In the order they are
/// drawn within a layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Blending {
    /// Depth written, texels below the cutout dropped.
    Opaque,
    /// A text display (`RenderPipelines.TEXT_POLYGON_OFFSET`): blended and
    /// depth written, so what lies behind and is drawn later stays behind.
    Text,
    /// Blended: an item or model with see-through texels. Depth is written
    /// in the entity and hand layers (vanilla `ITEM_TRANSLUCENT`,
    /// `ENTITY_TRANSLUCENT`), where they are drawn far to near; not for
    /// particles.
    Translucent,
    /// Added onto what is behind it (`BlendFunction.LIGHTNING`: source
    /// alpha and one), depth tested and written: lightning bolts.
    Additive,
    /// Slid by [`EntityDraw::scroll`] and added on without fog
    /// (`RenderPipelines.worldBorder`, `BlendFunction.OVERLAY`): the world
    /// border's wall, in [`RenderLayer::Border`].
    Overlay,
}

impl Blending {
    #[must_use]
    pub fn of(translucent: bool) -> Self {
        if translucent {
            Self::Translucent
        } else {
            Self::Opaque
        }
    }
}

/// Which enchanted-glint overlay a draw wants (`TextureTransform` scale).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Glint {
    #[default]
    None,
    /// GUI and first-person items, over a texture `texels` wide per UV unit
    /// (an atlas's side; 16 for a sprite with a texture of its own).
    Item { texels: u32 },
    /// Items held in the world, likewise.
    Entity { texels: u32 },
    /// Worn armor: scale 0.16, armor texture.
    Armor,
}

impl Glint {
    /// Vanilla's `TextureTransform` scales are for its atlas UVs; the same
    /// glint per 16-texel sprite over any atlas size, or a sprite's own UVs.
    #[must_use]
    pub fn scale(self) -> f32 {
        let per_sprite = |scale: f32, texels: u32| scale * texels.max(1).nearest_as::<f32>() / 16.0;
        match self {
            Self::None => 0.0,
            Self::Item { texels } => per_sprite(melon_world::glint::ITEM_SPRITE_SCALE, texels),
            Self::Entity { texels } => per_sprite(melon_world::glint::ENTITY_SPRITE_SCALE, texels),
            Self::Armor => melon_world::glint::ARMOR_SCALE,
        }
    }

    #[must_use]
    pub const fn on(self) -> bool {
        !matches!(self, Self::None)
    }

    pub(crate) const fn is_armor(self) -> bool {
        matches!(self, Self::Armor)
    }

    /// [`Self::Item`] when `foil`, else none.
    #[must_use]
    pub const fn item(foil: bool, texels: u32) -> Self {
        if foil {
            Self::Item { texels }
        } else {
            Self::None
        }
    }

    /// [`Self::Entity`] when `foil`, else none.
    #[must_use]
    pub const fn entity(foil: bool, texels: u32) -> Self {
        if foil {
            Self::Entity { texels }
        } else {
            Self::None
        }
    }

    /// [`Self::Armor`] when `foil`, else none.
    #[must_use]
    pub const fn armor(foil: bool) -> Self {
        if foil { Self::Armor } else { Self::None }
    }
}

/// The world's draw order, vanilla's (`LevelRenderer.renderLevel`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum RenderLayer {
    /// The cubemap or sky, behind everything. Drawn after the opaque
    /// terrain where the depth is still clear, which looks the same as
    /// vanilla's first and covered, and shades only what shows.
    Sky,
    /// Chunk meshes, depth-tested and alpha-cut.
    Terrain,
    /// Bodies in the world, depth-tested against the terrain.
    Entities,
    /// Entity blob shadows (`ShadowFeatureRenderer`): blended, no depth write.
    Shadows,
    /// Cracks on blocks being broken (`RenderPipelines.CRUMBLING`).
    Crumbling,
    /// The boat's water patch: its nearest depth into a target of its
    /// own, drawn before the scene's pass, behind which the translucent
    /// terrain is dropped (vanilla 26.4 `executeWaterMask`,
    /// `CHECK_WATER_MASK`). Drawn in its place only by a shader pack.
    WaterMask,
    /// Water, glass and ice: blended over everything solid, far to near.
    Translucent,
    /// Particles (`ParticleEngine.extract`).
    Particles,
    /// Clouds and rain/snow, over the translucent terrain.
    Atmosphere,
    /// The world border, after the weather (`LevelRenderer`'s
    /// `worldBorderRenderer.render` last in the translucent part).
    Border,
    /// The first-person hand: on top of the world, never inside a wall.
    Hand,
    /// `RenderTypes.outline`: an invisible glowing body, drawn only into the outline target.
    OutlineOnly,
}

impl RenderLayer {
    pub(crate) const ORDER: [RenderLayer; 11] = [
        RenderLayer::Terrain,
        RenderLayer::Sky,
        RenderLayer::Entities,
        RenderLayer::Shadows,
        RenderLayer::Crumbling,
        RenderLayer::WaterMask,
        RenderLayer::Translucent,
        RenderLayer::Particles,
        RenderLayer::Atmosphere,
        RenderLayer::Border,
        RenderLayer::Hand,
    ];

    /// `renderItemInHand` clears the depth buffer first, so terrain never covers the hand.
    pub(crate) const fn clears_depth(self) -> bool {
        matches!(self, RenderLayer::Hand)
    }

    /// Whether the layer has a projection FOV of its own.
    pub(crate) const fn has_own_fov(self) -> bool {
        matches!(self, RenderLayer::Hand)
    }
}

/// Cubemap sky around the camera (vanilla `CubeMap.render`).
pub struct Sky {
    /// Title-screen panorama.
    pub cubemap: Option<CubeMapId>,
    /// Camera orientation, no translation: the cubemap sits at infinity.
    pub view: Mat4,
    pub fov_y_degrees: f32,
    /// Sun, moon and stars, in the same rotation-only view.
    pub celestials: Vec<CelestialDraw>,
    /// Drawn over them, where the dimension has one.
    pub occluder: Option<SkyOccluder>,
}

/// `SkyRenderer.renderSkyOccluder`: the fog's colour over the sky below an
/// angle, faded in as a smoothstep from `angles.0` down to `angles.1`
/// degrees above the horizon (`melon_world::sky::occluder_alpha`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyOccluder {
    pub color: [f32; 3],
    /// `occluderStartAngle`, `occluderEndAngle`.
    pub angles: (f32, f32),
}

/// How a [`CelestialDraw`] is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkyKind {
    /// The sky's flat colour (`tint`'s rgb), faded into the fog.
    Disc,
    /// Over the sky colour, blended like `BlendFunction.TRANSLUCENT`.
    Glow,
    /// Sun, moon and stars (`BlendFunction.OVERLAY`).
    Celestial,
}

/// Which part of the sky a [`CelestialDraw`] is (a pack's `renderStage`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SkyPart {
    /// The sky's disc (`SKY`), the sunrise's fan (`SUNSET`), the dark disc
    /// below the horizon (`VOID`).
    Sky,
    Sunset,
    Void,
    Sun,
    Moon,
    Stars,
    /// The End's sky box (`CUSTOM_SKY`).
    Custom,
}

/// One mesh of the sky, camera-local (`SkyRenderer`).
pub struct CelestialDraw {
    pub kind: SkyKind,
    pub part: SkyPart,
    pub mesh: MeshId,
    pub atlas: TextureId,
    pub model: Mat4,
    /// Vertex colour multiplier.
    pub tint: [f32; 4],
}

/// The depth-tested terrain, drawn with a real (translating) camera.
pub struct WorldDraw {
    /// The visible parts of the chunk meshes' solid layer, near to far.
    pub chunks: Vec<ChunkDraw>,
    /// Their cutout layer (leaves, plants), near to far.
    pub cutout: Vec<ChunkDraw>,
    /// Their translucent layer, far to near.
    pub translucent: Vec<ChunkDraw>,
    /// The solid and cutout quads the GPU expands into draws, near to far
    /// (`expand.rs`); `chunks` and `cutout` then hold no quad meshes.
    pub sections: Vec<SectionDraw>,
    pub atlas: TextureId,
    /// Translate by `-cam_pos` then rotate (vanilla `Camera` order).
    pub view: Mat4,
    /// The camera position the view translates by.
    pub eye: glam::DVec3,
    /// `Globals.GameTime`: `((gameTime % 24000) + partialTick) / 24000`.
    pub game_time: f32,
    pub fov_y_degrees: f32,
    /// The hand's.
    pub hand_fov_y_degrees: f32,
    /// Far plane distance in blocks (vanilla `GameRenderer.depthFar`).
    pub far: f32,
    /// The lightmap colour at the player's eye, multiplied onto entity draws.
    pub ambient: [f32; 3],
    /// Time of day and brightness option: the frame's lightmap
    /// (`globals.rs`'s `lightmap_table`).
    pub lightmap: melon_world::lightmap::LightmapParams,
    /// The fog every drawn thing but the sky bodies is mixed into.
    pub fog: melon_world::fog::FogData,
    /// The dimension's shading of faces by direction (down, up, north, south, west, east).
    pub cardinal: [f32; 6],
    /// The warp the nether portal and nausea put on the view.
    pub distortion: Mat4,
    /// `GameRenderer.bobView`.
    pub bob: Mat4,
    /// One past the highest [`SectionCull::slot`] in use.
    pub section_slots: u32,
    /// What a shader pack's uniforms read of the world.
    pub pack: PackWorld,
}

impl WorldDraw {
    /// The vertical field of view `layer` is projected with.
    pub(crate) fn fov_for(&self, layer: RenderLayer) -> f32 {
        if layer.has_own_fov() {
            self.hand_fov_y_degrees
        } else {
            self.fov_y_degrees
        }
    }

    /// A chunk's `origin` relative to the camera's block, worked out in `f64`.
    #[must_use]
    pub fn offset(&self, origin: glam::IVec3) -> glam::Vec3 {
        (origin.as_dvec3() - self.eye.floor()).as_vec3()
    }

    /// `model`, relative to the block `origin`, made relative to the camera's block.
    pub(crate) fn relative_to(&self, model: Mat4, origin: glam::IVec3) -> Mat4 {
        let blocks = (origin - self.eye.floor().as_ivec3()).as_vec3();
        let mut relative = model;
        relative.w_axis += blocks.extend(0.0) * model.w_axis.w;
        relative
    }

    /// Where the camera is within its block.
    #[must_use]
    pub fn eye_fraction(&self) -> glam::Vec3 {
        (self.eye - self.eye.floor()).as_vec3()
    }

    /// This frame's light for a world draw, with `ambient` for its sentinel-lit vertices.
    #[must_use]
    pub fn light(&self, ambient: [f32; 4]) -> crate::pipeline::world::DrawLight {
        crate::pipeline::world::DrawLight {
            ambient,
            fog: crate::pipeline::world::FogInput::None,
            overlay: 0.0,
            glint_scale: 0.0,
            scroll: None,
            pack_ids: [-1.0; 2],
            pack_item: 0,
            from_atlas: false,
        }
    }
}

/// What a shader pack's uniforms read of the world beyond the draws
/// (the format's `worldTime`, `rainStrength`, `eyeBrightness`, ...).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PackWorld {
    /// Ticks into the day (`0..24000`), and whole days.
    pub world_time: i32,
    pub world_day: i32,
    pub moon_phase: i32,
    /// The sun's angle in radians (`EnvironmentAttributes.SUN_ANGLE`: 0 at noon).
    pub sun_angle: f32,
    pub rain: f32,
    pub thunder: f32,
    pub sky_color: [f32; 3],
    /// What the eye is in: 0 air, 1 water, 2 lava, 3 powder snow.
    pub eye_in: i32,
    /// Block and sky light at the eye, `0..15`.
    pub eye_light: [u8; 2],
    pub night_vision: f32,
    pub blindness: f32,
    /// Darkness' blend factor (`darknessFactor`), and its pulse in the
    /// lightmap (`darknessLightFactor`).
    pub darkness: f32,
    pub darkness_light: f32,
    /// `EndFlashState`: the flash's intensity and its x and y angles in
    /// degrees (`endFlashIntensity`, `endFlashPosition`).
    pub end_flash: f32,
    pub end_flash_angles: [f32; 2],
    /// `Options.gamma`.
    pub screen_brightness: f32,
    pub hide_gui: bool,
    /// The main and off hand's item (`stone`; empty for none), for
    /// `heldItemId`.
    pub held_items: [&'static str; 2],
    /// The light the main and off hand's block items give, `0..15`.
    pub held_light: [u8; 2],
    pub player: PackPlayer,
    /// The player's eye in the world (the camera's in first person), and
    /// where it looks.
    pub eye: glam::DVec3,
    pub look: glam::Vec3,
    /// The dimension's cloud height, its bottom and its height in blocks.
    pub cloud_height: f32,
    pub bedrock_level: i32,
    pub height_limit: i32,
    pub biome: PackBiome,
    /// A lightning bolt, from the camera, for `lightningBoltPosition`.
    pub lightning: Option<glam::Vec3>,
}

/// The biome at the eye, as `biome`, `biome_precipitation`, `temperature`
/// and `rainfall` read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PackBiome {
    /// `melon_shaderpack::biomes::id`.
    pub id: i32,
    /// `PPT_NONE`, `PPT_RAIN` or `PPT_SNOW`.
    pub precipitation: i32,
    /// `biome_category`: `melon_shaderpack::biomes::category`.
    pub category: i32,
    /// The biome's temperature and downfall.
    pub temperature: f32,
    pub rainfall: f32,
}

impl Default for PackBiome {
    /// Plains, as an unloaded chunk reads.
    fn default() -> Self {
        Self {
            id: 1,
            precipitation: 1,
            // `CAT_PLAINS`.
            category: 5,
            temperature: 0.8,
            rainfall: 0.4,
        }
    }
}

impl Default for PackWorld {
    fn default() -> Self {
        Self {
            world_time: 0,
            world_day: 0,
            moon_phase: 0,
            sun_angle: 0.0,
            rain: 0.0,
            thunder: 0.0,
            sky_color: [0.0; 3],
            eye_in: 0,
            eye_light: [0; 2],
            night_vision: 0.0,
            blindness: 0.0,
            darkness: 0.0,
            darkness_light: 0.0,
            end_flash: 0.0,
            end_flash_angles: [0.0; 2],
            screen_brightness: 0.0,
            hide_gui: false,
            held_items: [""; 2],
            held_light: [0; 2],
            player: PackPlayer::default(),
            eye: glam::DVec3::ZERO,
            look: glam::Vec3::NEG_Z,
            // Vanilla's overworld.
            cloud_height: 192.33,
            bedrock_level: -64,
            height_limit: 384,
            biome: PackBiome::default(),
            lightning: None,
        }
    }
}

melon_core::bits! {
    /// [`PackPlayer`]'s on/off fields.
    pub enum PlayerState {
        Sneaking,
        Sprinting,
        /// Hurt, and for a moment after.
        Hurt,
        Invisible,
        Burning,
        OnGround,
        Spectator,
        RightHanded,
    }
}

/// The player as a shader pack's status uniforms read it
/// (`currentPlayerHealth`, `is_sneaking`, ...).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PackPlayer {
    /// Health, hunger, air and armour: the current value over the
    /// maximum (`0..1`), and the maximum. -1 where the format has none
    /// (health, hunger and air in creative and spectator mode).
    pub health: [f32; 2],
    pub hunger: [f32; 2],
    pub air: [f32; 2],
    pub armor: [f32; 2],
    /// The [`PlayerState`]s that are on.
    pub state: Bits<PlayerState>,
    /// `LocalPlayer.getCurrentMood`, `0..1`.
    pub mood: f32,
}

impl Default for PackPlayer {
    /// A player at full health on the ground, as no world gives one.
    fn default() -> Self {
        Self {
            health: [1.0, 20.0],
            hunger: [1.0, 20.0],
            air: [1.0, 300.0],
            armor: [0.0, 50.0],
            state: Bits::of(&[PlayerState::OnGround, PlayerState::RightHanded]),
            mood: 0.0,
        }
    }
}

/// A run of one chunk mesh: one or more neighbouring sections the culling let through.
/// `Copy`, so draw lists move as plain memory.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChunkDraw {
    pub mesh: TerrainMesh,
    /// Where the chunk-local mesh starts in the world, in blocks.
    pub origin: glam::IVec3,
    /// Quads of a [`TerrainMesh::Quads`] mesh, vertices of a vertex mesh
    /// (a sorted mesh draws all of them).
    pub range: core::range::Range<u32>,
    /// The section it belongs to, for occlusion culling; `None` is never culled.
    pub cull: Option<SectionCull>,
}

/// A section as the occlusion culling knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionCull {
    /// Where its visibility is kept from frame to frame. Its solid and
    /// cutout draws share it, so they always go in the same phase.
    pub slot: u32,
    /// Its bottom, in blocks above the draw's `origin`.
    pub bottom: i32,
}

impl ChunkDraw {
    /// Vertices this draw shades: four per quad.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        let len = self.range.end.saturating_sub(self.range.start) as usize;
        match self.mesh {
            TerrainMesh::Quads(_) | TerrainMesh::Compact { .. } => len * 4,
            TerrainMesh::Vertices(_) | TerrainMesh::Sorted { .. } => len,
        }
    }
}

/// A section's solid or cutout quads, expanded into their draws on the GPU
/// from the section's record ([`crate::Renderer::set_section_record`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionDraw {
    /// The record's slot (bits 0-19), the layer (bit 20 set for cutout)
    /// and the facing groups drawn (bits 21-31), as `expand.comp` reads it.
    pub word: u32,
    /// The quad block the layer's mesh is in ([`crate::Renderer::quad_block`]).
    pub block: u16,
    /// How many draws it expands to ([`crate::cull::expand::layer_draws`]).
    pub draws: u16,
}

impl SectionDraw {
    /// Most record slots there can be.
    pub const SLOTS: u32 = 1 << 20;

    #[must_use]
    pub fn new(slot: u32, cutout: bool, shown: u32, block: u16, draws: u16) -> Self {
        debug_assert!(slot < Self::SLOTS && shown < 1 << melon_world::terrain::FACINGS);
        Self {
            word: slot | u32::from(cutout) << 20 | shown << 21,
            block,
            draws,
        }
    }

    #[must_use]
    pub fn slot(self) -> u32 {
        self.word & (Self::SLOTS - 1)
    }

    #[must_use]
    pub fn cutout(self) -> bool {
        self.word >> 20 & 1 != 0
    }

    /// Bit per facing group: whether it is drawn.
    #[must_use]
    pub fn shown(self) -> u32 {
        self.word >> 21
    }
}

/// What the GPU keeps of a section with solid or cutout quads, to expand
/// its [`SectionDraw`]s from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionRecord {
    /// Where its quads' positions count from: the column's corner at the world's bottom.
    pub origin: glam::IVec3,
    /// Its bottom, in blocks above `origin`.
    pub bottom: i32,
    /// Its solid then cutout quads, and where each facing group ends among them.
    pub layers: [Option<(QuadMeshId, [u32; melon_world::terrain::FACINGS])>; 2],
}

/// A chunk mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TerrainMesh {
    Quads(QuadMeshId),
    Vertices(MeshId),
    /// Vertices drawn through their own index list: the translucent
    /// terrain, whose order changes as the camera moves.
    Sorted {
        vertices: MeshId,
        indices: IndexMeshId,
    },
    /// The same as compact quads, drawn in the order of `order`.
    Compact {
        quads: crate::TranslucentId,
        order: IndexMeshId,
    },
}

/// One texture's particles of a frame (`ParticleEngine.extract`).
#[derive(Clone, Copy)]
pub struct ParticleDraw {
    pub mesh: ParticleMeshId,
    pub atlas: TextureId,
    /// The block the quads' centres are relative to.
    pub origin: glam::IVec3,
    /// Blended, after the cut out ones.
    pub translucent: bool,
}

/// A baked quad corner in the quad table `terrain.vert` reads.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QuadCorner {
    pub pos: [f32; 3],
    pub uv: [u16; 2],
    pub color: [u8; 4],
    /// [`WorldVertex::face`], as the shader's `uint`.
    pub face: u32,
}

impl From<WorldVertex> for QuadCorner {
    fn from(v: WorldVertex) -> Self {
        let unorm16 = |t: f32| (t.clamp(0.0, 1.0) * 65535.0).round().saturating_as::<u16>();
        Self {
            pos: v.pos,
            uv: v.uv.map(unorm16),
            color: v.color,
            face: u32::from(v.face),
        }
    }
}

const _: () = assert!(std::mem::size_of::<QuadCorner>() == 24);
// SAFETY: `repr(C)`, every field `Pod`, and the size above is the fields' sum: no padding.
unsafe impl Pod for QuadCorner {}

// A 16-byte corner (one `uvec4` load in `terrain.vert`), tried 2026-11-13 and
// left off: on an RTX 3080 at 4K it made no measurable difference, at
// render distance 8 or 32 (solid and cutout terrain within ±1 %, see
// `performance/c16-*`, `fab-c16-*` against `c24-*`, `fab-c24-*`), and it
// rounds rotated elements to 1/4096 of a block where floats keep them
// exact. The commented-out shader half is in `terrain.vert`.
//
// pub struct QuadCorner {
//     /// x, y, z in fixed point, [`QuadCorner::POS_SCALE`] steps per block.
//     pub pos: [i16; 3],
//     /// [`WorldVertex::face`].
//     pub face: u16,
//     pub uv: [u16; 2],
//     pub color: [u8; 4],
// }
//
// impl QuadCorner {
//     /// Fixed-point steps per block: every 1/16 of a model is exact, and
//     /// rotated elements are off by at most 1/8192 of a block. Reaches
//     /// ±8 blocks; models reach -1..2 (`BlockElement`'s -16..32).
//     pub const POS_SCALE: f32 = 4096.0;
//
//     /// Whether `pos` fits the fixed point without clamping.
//     pub fn fits(pos: [f32; 3]) -> bool {
//         pos.iter()
//             .all(|&p| (p * Self::POS_SCALE).round().abs() <= f32::from(i16::MAX))
//     }
// }
//
// impl From<WorldVertex> for QuadCorner {
//     fn from(v: WorldVertex) -> Self {
//         let unorm16 = |t: f32| (t.clamp(0.0, 1.0) * 65535.0).round() as u16;
//         let fixed = |p: f32| {
//             (p * Self::POS_SCALE)
//                 .round()
//                 .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
//         };
//         Self {
//             pos: v.pos.map(fixed),
//             face: u16::from(v.face),
//             uv: v.uv.map(unorm16),
//             color: v.color,
//         }
//     }
// }
//
// const _: () = assert!(std::mem::size_of::<QuadCorner>() == 16);
//
// In `Renderer::set_quad_table`, before converting:
//     let outside = corners.iter().filter(|v| !QuadCorner::fits(v.pos)).count();
//     if outside > 0 {
//         eprintln!("Quad-Tabelle: {outside} Ecken ausserhalb von ±8 Bloecken, abgeschnitten");
//     }
//
// Its test:
//     #[test]
//     fn quad_corners_keep_sixteenths_exact_and_rotations_close() {
//         let back = |c: QuadCorner| c.pos.map(|p| f32::from(p) / QuadCorner::POS_SCALE);
//         let model = WorldVertex::new([-1.0, 2.0, 0.0625 * 7.0], [0.5, 0.25], [1.0; 3]);
//         assert_eq!(back(model.into()), [-1.0, 2.0, 0.4375]);
//         let rotated = 0.5 + 0.5 * std::f32::consts::FRAC_1_SQRT_2;
//         let corner = QuadCorner::from(WorldVertex::new([rotated; 3], [0.0; 2], [1.0; 3]));
//         for p in back(corner) {
//             assert!((p - rotated).abs() <= 0.5 / QuadCorner::POS_SCALE);
//         }
//         assert!(QuadCorner::fits([7.9, -7.9, 0.0]));
//         assert!(!QuadCorner::fits([8.5, 0.0, 0.0]));
//     }

/// What the depth buffer is cleared to: the far plane, with reversed depth.
pub(crate) const DEPTH_CLEAR: f32 = 0.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbouring_chunks_share_their_corners_exactly() {
        let world = WorldDraw {
            chunks: Vec::new(),
            cutout: Vec::new(),
            translucent: Vec::new(),
            sections: Vec::new(),
            atlas: melon_base::gfx::TextureId(0),
            view: Mat4::IDENTITY,
            eye: glam::DVec3::new(1234.567, 70.31, -987.654),
            game_time: 0.0,
            fov_y_degrees: 70.0,
            hand_fov_y_degrees: 70.0,
            far: 256.0,
            ambient: [1.0; 3],
            lightmap: melon_world::lightmap::LightmapParams::overworld([1.0; 3], 0.5),
            fog: melon_world::fog::FogData::NONE,
            cardinal: [1.0; 6],
            distortion: Mat4::IDENTITY,
            bob: Mat4::IDENTITY,
            section_slots: 0,
            pack: PackWorld::default(),
        };
        for x in [1216, 1232, -1008, -992] {
            let a = world.offset(glam::IVec3::new(x, 0, -992));
            let b = world.offset(glam::IVec3::new(x + 16, 0, -992));
            let corner = glam::Vec3::new(16.0, 62.888_89, 3.0);
            assert_eq!(corner + a, corner - glam::Vec3::X * 16.0 + b);
        }
        let fraction = world.eye_fraction();
        assert!(fraction.min_element() >= 0.0 && fraction.max_element() < 1.0);
    }
}
