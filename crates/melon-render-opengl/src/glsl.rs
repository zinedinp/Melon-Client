//! Melon's shaders as the GLSL 330 this crate's build wrote
//! (`shaders/glsl.rs`): the GL floor's variants.

use melon_render::shaders::Shader;

/// A vertex shader's two builds: depth zero to one (`glClipControl`), and
/// mapped to GL's -1 to 1.
type Vertex = (&'static str, &'static str);

/// `<name>.glsl` and `<name>.fixup.glsl` from `OUT_DIR`.
macro_rules! vertex {
    ($name:literal) => {
        (
            include_str!(concat!(env!("OUT_DIR"), "/", $name, ".glsl")),
            include_str!(concat!(env!("OUT_DIR"), "/", $name, ".fixup.glsl")),
        )
    };
}

/// `<name>.glsl` from `OUT_DIR`.
macro_rules! fragment {
    ($name:literal) => {
        include_str!(concat!(env!("OUT_DIR"), "/", $name, ".glsl"))
    };
}

/// `shader`'s GLSL, `zero_to_one`: the device has clip control. Empty for
/// the compact translucent quads', the compute and the HDR output's
/// shaders: the floor makes none of their pipelines.
pub(crate) fn code(shader: Shader, zero_to_one: bool) -> &'static str {
    let vertex = |(own, fixup): Vertex| if zero_to_one { own } else { fixup };
    match shader {
        Shader::SkyVert => vertex(vertex!("sky.vert")),
        Shader::SkyFrag => fragment!("sky.frag"),
        Shader::BlurVert => vertex(vertex!("blur.vert")),
        Shader::BlurFrag => fragment!("blur.frag"),
        Shader::PackComposeFrag => fragment!("pack_compose.frag"),
        Shader::SkyDiscVert => vertex(vertex!("skydisc.vert")),
        Shader::SkyDiscFrag => fragment!("skydisc.frag"),
        Shader::SkyOccluderVert => vertex(vertex!("sky_occluder.vert")),
        Shader::SkyOccluderFrag => fragment!("sky_occluder.frag"),
        Shader::BlitSkyFrag => fragment!("blit_sky.frag"),
        Shader::BlitCloudsFrag => fragment!("blit_clouds.frag"),
        Shader::BlitCloudsOitBoundsFrag => fragment!("blit_clouds_oit_bounds.frag"),
        Shader::BlitCloudsOitTransmittanceFrag => fragment!("blit_clouds_oit_transmittance.frag"),
        Shader::BlitCloudsOitAccumulateFrag => fragment!("blit_clouds_oit_accumulate.frag"),
        Shader::WorldVert => vertex(vertex!("world.vert")),
        Shader::WeatherVert => vertex(vertex!("weather.vert")),
        Shader::ParticleVert => vertex(vertex!("particle.vert")),
        Shader::LinesVert => vertex(vertex!("lines.vert")),
        Shader::WorldFrag => fragment!("world.frag"),
        Shader::WorldCelestialFrag => fragment!("world_celestial.frag"),
        Shader::WorldLightningFrag => fragment!("world_lightning.frag"),
        Shader::WorldSkyGlowFrag => fragment!("world_sky_glow.frag"),
        Shader::WorldGlintFrag => fragment!("world_glint.frag"),
        Shader::WorldSolidFrag => fragment!("world_solid.frag"),
        Shader::WorldCutoutTerrainFrag => fragment!("world_cutout_terrain.frag"),
        Shader::WorldTranslucentTerrainFrag => fragment!("world_translucent_terrain.frag"),
        Shader::WorldWeatherFrag => fragment!("world_weather.frag"),
        Shader::WorldCrumblingFrag => fragment!("world_crumbling.frag"),
        Shader::WorldCloudsFrag => fragment!("world_clouds.frag"),
        Shader::WorldWaterMaskFrag => fragment!("world_water_mask.frag"),
        Shader::WorldScrollFrag => fragment!("world_scroll.frag"),
        Shader::WorldBorderFrag => fragment!("world_border.frag"),
        Shader::WorldOutlineFrag => fragment!("world_outline.frag"),
        Shader::TerrainVert => vertex(vertex!("terrain.vert")),
        Shader::TerrainIndirectVert => vertex(vertex!("terrain_indirect.vert")),
        Shader::WorldIndirectVert => vertex(vertex!("world_indirect.vert")),
        Shader::WorldTranslucentTerrainOitBoundsFrag => {
            fragment!("world_translucent_terrain_oit_bounds.frag")
        }
        Shader::WorldTranslucentTerrainOitTransmittanceFrag => {
            fragment!("world_translucent_terrain_oit_transmittance.frag")
        }
        Shader::WorldTranslucentTerrainOitAccumulateFrag => {
            fragment!("world_translucent_terrain_oit_accumulate.frag")
        }
        Shader::WorldOitBoundsFrag => fragment!("world_oit_bounds.frag"),
        Shader::WorldOitTransmittanceFrag => fragment!("world_oit_transmittance.frag"),
        Shader::WorldOitAccumulateFrag => fragment!("world_oit_accumulate.frag"),
        Shader::WorldWeatherOitBoundsFrag => fragment!("world_weather_oit_bounds.frag"),
        Shader::WorldWeatherOitTransmittanceFrag => {
            fragment!("world_weather_oit_transmittance.frag")
        }
        Shader::WorldWeatherOitAccumulateFrag => fragment!("world_weather_oit_accumulate.frag"),
        Shader::OitCullFrag => fragment!("oit_cull.frag"),
        Shader::OitCompositeFrag => fragment!("oit_composite.frag"),
        Shader::TranslucentVert
        | Shader::ExpandComp
        | Shader::HizComp
        | Shader::HizLevelComp
        | Shader::OcclusionSelectComp
        | Shader::OcclusionComp
        | Shader::CompactComp
        | Shader::OutputPqFrag
        | Shader::OutputHlgFrag
        | Shader::OutputScrgbFrag
        | Shader::OutputSrgbFrag
        | Shader::OutputLinearFrag
        | Shader::OutputGamma22Frag
        | Shader::OutputMergeFrag
        | Shader::HdrStatsComp => "",
    }
}
