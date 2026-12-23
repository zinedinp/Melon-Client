//! Melon's own shaders, by the file each is built from; the platform gives
//! their code ([`crate::Platform::shader`]): SPIR-V on Vulkan.

use majestix_core::backend::Backend;

/// One of Melon's shaders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shader {
    /// The sky cube.
    ///
    /// `sky.vert`.
    SkyVert,
    /// `sky.frag`.
    SkyFrag,
    /// The full-screen triangle: the menu blur's, the compose's.
    ///
    /// `blur.vert`.
    BlurVert,
    /// The menu blur, one axis per run.
    ///
    /// `blur.frag`.
    BlurFrag,
    /// A shader pack's last image, or the frame kept while one loads.
    ///
    /// `pack_compose.frag`.
    PackComposeFrag,
    /// The sky's flat colour, faded into the fog.
    ///
    /// `skydisc.vert`.
    SkyDiscVert,
    /// `skydisc.frag`.
    SkyDiscFrag,
    /// The fog's colour over the sky below the horizon (vanilla
    /// `core/sky_occluder`), a full-screen triangle.
    ///
    /// `sky_occluder.vert`.
    SkyOccluderVert,
    /// `sky_occluder.frag`.
    SkyOccluderFrag,
    /// Improved Fog's sky target laid behind the terrain (vanilla
    /// `RenderPipelines.BLIT_SKY`), drawn with `blur.vert`.
    ///
    /// `blit_sky.frag`.
    BlitSkyFrag,
    /// The clouds' own target laid into the scene at their depth (vanilla
    /// `core/blit_clouds`).
    ///
    /// `blit_clouds.frag`.
    BlitCloudsFrag,
    /// The clouds' target into Improved Transparency's stages (vanilla
    /// `RenderPipelines.blitClouds(stage)`).
    ///
    /// `blit_clouds_oit_bounds.frag`.
    BlitCloudsOitBoundsFrag,
    /// `blit_clouds_oit_transmittance.frag`.
    BlitCloudsOitTransmittanceFrag,
    /// `blit_clouds_oit_accumulate.frag`.
    BlitCloudsOitAccumulateFrag,
    /// Vertex meshes: entities, fluids, the sky's parts.
    ///
    /// `world.vert`.
    WorldVert,
    /// The same, each draw's offset per instance: the translucent terrain's multi-draws.
    ///
    /// `world_indirect.vert`.
    WorldIndirectVert,
    /// Rain and snow.
    ///
    /// `weather.vert`.
    WeatherVert,
    /// A quad per particle.
    ///
    /// `particle.vert`.
    ParticleVert,
    /// Lines and points of a width in pixels.
    ///
    /// `lines.vert`.
    LinesVert,
    /// The world's fragments, and its variants.
    ///
    /// `world.frag`.
    WorldFrag,
    /// `world_celestial.frag`.
    WorldCelestialFrag,
    /// `world_lightning.frag`.
    WorldLightningFrag,
    /// `world_sky_glow.frag`.
    WorldSkyGlowFrag,
    /// `world_glint.frag`.
    WorldGlintFrag,
    /// `world_solid.frag`.
    WorldSolidFrag,
    /// `world_cutout_terrain.frag`.
    WorldCutoutTerrainFrag,
    /// `world_translucent_terrain.frag`.
    WorldTranslucentTerrainFrag,
    /// `world_weather.frag`.
    WorldWeatherFrag,
    /// `world_crumbling.frag`.
    WorldCrumblingFrag,
    /// `world_clouds.frag`.
    WorldCloudsFrag,
    /// `world_water_mask.frag`.
    WorldWaterMaskFrag,
    /// `world_scroll.frag`.
    WorldScrollFrag,
    /// `world_border.frag`.
    WorldBorderFrag,
    /// `world_outline.frag`.
    WorldOutlineFrag,
    /// Improved Transparency's stages (`pass::oit`) of the translucent
    /// terrain, of [`Self::WorldFrag`] and of [`Self::WorldWeatherFrag`].
    ///
    /// `world_translucent_terrain_oit_bounds.frag`.
    WorldTranslucentTerrainOitBoundsFrag,
    /// `world_translucent_terrain_oit_transmittance.frag`.
    WorldTranslucentTerrainOitTransmittanceFrag,
    /// `world_translucent_terrain_oit_accumulate.frag`.
    WorldTranslucentTerrainOitAccumulateFrag,
    /// `world_oit_bounds.frag`.
    WorldOitBoundsFrag,
    /// `world_oit_transmittance.frag`.
    WorldOitTransmittanceFrag,
    /// `world_oit_accumulate.frag`.
    WorldOitAccumulateFrag,
    /// `world_weather_oit_bounds.frag`.
    WorldWeatherOitBoundsFrag,
    /// `world_weather_oit_transmittance.frag`.
    WorldWeatherOitTransmittanceFrag,
    /// `world_weather_oit_accumulate.frag`.
    WorldWeatherOitAccumulateFrag,
    /// Improved Transparency's full-screen passes: the opaque fragments'
    /// depth (vanilla `core/oit_depth_bounds_cull`) and the composite
    /// (`core/oit_composite`).
    ///
    /// `oit_cull.frag`.
    OitCullFrag,
    /// `oit_composite.frag`.
    OitCompositeFrag,
    /// Terrain quads.
    ///
    /// `terrain.vert`.
    TerrainVert,
    /// The same, as multi-draws.
    ///
    /// `terrain_indirect.vert`.
    TerrainIndirectVert,
    /// The translucent terrain from compact quads.
    ///
    /// `translucent.vert`.
    TranslucentVert,
    /// The terrain's multi-draws expanded per section.
    ///
    /// `expand.comp`.
    ExpandComp,
    /// Occlusion culling: the depth pyramid, its levels, the phases, the packing.
    ///
    /// `hiz.comp`.
    HizComp,
    /// `hiz_level.comp`.
    HizLevelComp,
    /// `occlusion_select.comp`.
    OcclusionSelectComp,
    /// `occlusion.comp`.
    OcclusionComp,
    /// `compact.comp`.
    CompactComp,
}

/// What gives a shader's code for a device: the platform's.
pub type Code<B> = fn(&<B as Backend>::Device, Shader) -> &'static <B as Backend>::ShaderCode;
